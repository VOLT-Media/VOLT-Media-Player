//! The Cast v2 wire format: a length-prefixed protobuf `CastMessage` over TLS.
//!
//! The message has seven scalar fields and has not changed since 2013, so it is
//! encoded by hand instead of adding a protobuf compiler to the build.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";

/// The protocol's own limit for one message.
const MAX_FRAME_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastMessage {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    /// JSON text. Binary payloads (device authentication) are read as empty.
    pub payload: String,
}

impl CastMessage {
    pub fn json(source: &str, destination: &str, namespace: &str, payload: &Value) -> Self {
        Self {
            source: source.into(),
            destination: destination.into(),
            namespace: namespace.into(),
            payload: payload.to_string(),
        }
    }

    pub fn value(&self) -> Value {
        serde_json::from_str(&self.payload).unwrap_or_default()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0x08, 0x00]; // protocol_version = CASTV2_1_0
        for (field, text) in [
            (2, &self.source),
            (3, &self.destination),
            (4, &self.namespace),
        ] {
            push_text(&mut out, field, text);
        }
        out.extend([0x28, 0x00]); // payload_type = STRING
        push_text(&mut out, 6, &self.payload);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut message = Self {
            source: String::new(),
            destination: String::new(),
            namespace: String::new(),
            payload: String::new(),
        };
        let mut rest = bytes;
        while !rest.is_empty() {
            let key = take_varint(&mut rest)?;
            match key & 7 {
                0 => {
                    take_varint(&mut rest)?;
                }
                1 => {
                    take(&mut rest, 8)?;
                }
                5 => {
                    take(&mut rest, 4)?;
                }
                2 => {
                    let length = usize::try_from(take_varint(&mut rest)?)?;
                    let value = take(&mut rest, length)?;
                    let target = match key >> 3 {
                        2 => &mut message.source,
                        3 => &mut message.destination,
                        4 => &mut message.namespace,
                        6 => &mut message.payload,
                        _ => continue,
                    };
                    *target = std::str::from_utf8(value)
                        .context("cast message text is not UTF-8")?
                        .to_string();
                }
                kind => bail!("unsupported field type {kind} in cast message"),
            }
        }
        Ok(message)
    }
}

pub async fn write_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    message: &CastMessage,
) -> Result<()> {
    let body = message.encode();
    if body.len() > MAX_FRAME_BYTES {
        bail!("cast message is too large");
    }
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend(body);
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_message<R: AsyncRead + Unpin>(reader: &mut R) -> Result<CastMessage> {
    let length = reader.read_u32().await? as usize;
    if length > MAX_FRAME_BYTES {
        bail!("cast device sent an oversized message");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    CastMessage::decode(&body)
}

fn push_text(out: &mut Vec<u8>, field: u8, text: &str) {
    out.push(field << 3 | 2);
    let mut length = text.len();
    while length >= 0x80 {
        out.push(length as u8 | 0x80);
        length >>= 7;
    }
    out.push(length as u8);
    out.extend(text.as_bytes());
}

fn take<'a>(rest: &mut &'a [u8], length: usize) -> Result<&'a [u8]> {
    let (value, tail) = rest
        .split_at_checked(length)
        .context("cast message is truncated")?;
    *rest = tail;
    Ok(value)
}

fn take_varint(rest: &mut &[u8]) -> Result<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = take(rest, 1)?[0];
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("invalid number in cast message")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(payload: String) -> CastMessage {
        CastMessage {
            source: "sender-0".into(),
            destination: "receiver-0".into(),
            namespace: NS_RECEIVER.into(),
            payload,
        }
    }

    #[test]
    fn matches_the_published_wire_format() {
        // protocol_version, source_id "a", destination_id "b", namespace "c",
        // payload_type, payload_utf8 "{}".
        let bytes = [
            0x08, 0, 0x12, 1, b'a', 0x1a, 1, b'b', 0x22, 1, b'c', 0x28, 0, 0x32, 2, b'{', b'}',
        ];
        let expected = CastMessage {
            source: "a".into(),
            destination: "b".into(),
            namespace: "c".into(),
            payload: "{}".into(),
        };
        assert_eq!(expected.encode(), bytes);
        assert_eq!(CastMessage::decode(&bytes).unwrap(), expected);
    }

    #[tokio::test]
    async fn long_messages_round_trip() {
        let sent = message("é".repeat(5_000));
        let mut wire = Vec::new();
        write_message(&mut wire, &sent).await.unwrap();
        assert_eq!(read_message(&mut wire.as_slice()).await.unwrap(), sent);
    }

    #[tokio::test]
    async fn hostile_input_is_refused() {
        for body in [&[0x12, 0x7f, b'a'][..], &[0xff; 12], &[0x13]] {
            assert!(CastMessage::decode(body).is_err());
        }
        let oversized = (MAX_FRAME_BYTES as u32 + 1).to_be_bytes();
        assert!(read_message(&mut oversized.as_slice()).await.is_err());
        assert!(
            write_message(&mut Vec::new(), &message("x".repeat(MAX_FRAME_BYTES)))
                .await
                .is_err()
        );
    }
}
