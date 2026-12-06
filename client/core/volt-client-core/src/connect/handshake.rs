//! `GET /api/volt/handshake`: the one route an unauthorised client can read.
//!
//! It proves the address is a Volt server and reports whether this client is
//! authorised. Server name, id and version are only present once approved.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const HANDSHAKE_PATH: &str = "/api/volt/handshake";
pub const VOLT_PRODUCT: &str = "volt";
/// Lets a client without a token learn its own pending/denied state.
pub const CLIENT_DEVICE_ID_HEADER: &str = "X-Volt-Client-Device-Id";
pub const CLIENT_DEVICE_ID_QUERY: &str = "clientDeviceId";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HandshakeAuthorization {
    /// The client has not asked yet (or its token is unknown to the server).
    Required,
    Pending,
    Approved,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHandshake {
    pub product: String,
    pub protocol: u32,
    pub client_authorization: HandshakeAuthorization,
    /// `None` unless the client is approved.
    #[serde(default)]
    pub owner_setup_required: Option<bool>,
    #[serde(default, alias = "id", skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    #[serde(default, alias = "name", skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(default, alias = "version", skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
}

impl ServerHandshake {
    pub fn is_approved(&self) -> bool {
        self.client_authorization == HandshakeAuthorization::Approved
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeError {
    /// The address answered, but not with a Volt handshake.
    NotVolt,
}

impl std::fmt::Display for HandshakeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Not a Volt server")
    }
}

impl std::error::Error for HandshakeError {}

/// Validate a decoded handshake body.
pub fn parse_handshake(body: &Value) -> Result<ServerHandshake, HandshakeError> {
    let handshake: ServerHandshake =
        serde_json::from_value(body.clone()).map_err(|_| HandshakeError::NotVolt)?;
    if handshake.product != VOLT_PRODUCT || handshake.protocol == 0 {
        return Err(HandshakeError::NotVolt);
    }
    Ok(handshake)
}

pub fn handshake_url(endpoint: &str) -> String {
    format!("{}{HANDSHAKE_PATH}", endpoint.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{HandshakeAuthorization, HandshakeError, handshake_url, parse_handshake};

    #[test]
    fn parses_unapproved_handshake_without_server_details() {
        let handshake = parse_handshake(&json!({
            "product": "volt",
            "protocol": 1,
            "clientAuthorization": "pending",
            "ownerSetupRequired": null
        }))
        .expect("valid handshake");

        assert_eq!(
            handshake.client_authorization,
            HandshakeAuthorization::Pending
        );
        assert_eq!(handshake.owner_setup_required, None);
        assert_eq!(handshake.server_name, None);
        assert!(!handshake.is_approved());
    }

    #[test]
    fn parses_approved_handshake_with_identity_aliases() {
        let handshake = parse_handshake(&json!({
            "product": "volt",
            "protocol": 1,
            "clientAuthorization": "approved",
            "ownerSetupRequired": false,
            "id": "srv_1",
            "name": "Living room",
            "version": "0.4.0"
        }))
        .expect("valid handshake");

        assert!(handshake.is_approved());
        assert_eq!(handshake.owner_setup_required, Some(false));
        assert_eq!(handshake.server_id.as_deref(), Some("srv_1"));
        assert_eq!(handshake.server_name.as_deref(), Some("Living room"));
        assert_eq!(handshake.server_version.as_deref(), Some("0.4.0"));
    }

    #[test]
    fn rejects_other_products() {
        assert_eq!(
            parse_handshake(&json!({ "product": "jellyfin", "protocol": 1, "clientAuthorization": "approved" })),
            Err(HandshakeError::NotVolt)
        );
        assert_eq!(
            parse_handshake(&json!({ "status": "ok" })),
            Err(HandshakeError::NotVolt)
        );
    }

    #[test]
    fn handshake_url_joins_endpoint() {
        assert_eq!(
            handshake_url("http://volt.local:7070/"),
            "http://volt.local:7070/api/volt/handshake"
        );
    }
}
