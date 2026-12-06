use anyhow::{Context, Result};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeSessionSnapshot {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub auth_snapshot: Value,
}

pub fn native_session_snapshot(
    payload: &Value,
    allow_refresh_token: bool,
) -> Result<NativeSessionSnapshot> {
    let access_token = required_string(payload, "accessToken")?;
    let refresh_token = if allow_refresh_token {
        payload
            .get("refreshToken")
            .and_then(Value::as_str)
            .map(ToString::to_string)
    } else {
        None
    };
    let viewer = payload.get("viewer").cloned().unwrap_or(Value::Null);
    let access = payload
        .get("access")
        .cloned()
        .or_else(|| viewer.get("access").cloned())
        .unwrap_or_else(empty_access);
    let auth_snapshot = json!({
        "isAuthenticated": true,
        "viewer": viewer,
        "access": access,
        "session": payload.get("session").cloned().unwrap_or(Value::Null),
        "accessToken": access_token.clone(),
        "refreshToken": refresh_token.clone(),
        "accessTokenExpiresAtMs": parse_expiry_ms(payload.get("accessTokenExpiresAtMs")),
    });

    Ok(NativeSessionSnapshot {
        access_token,
        refresh_token,
        auth_snapshot,
    })
}

pub fn signed_out_auth_snapshot() -> Value {
    json!({
        "isAuthenticated": false,
        "viewer": null,
        "access": empty_access(),
        "session": null,
        "accessToken": null,
        "refreshToken": null,
        "accessTokenExpiresAtMs": null,
    })
}

fn required_string(value: &Value, key: &str) -> Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(ToString::to_string)
        .with_context(|| format!("{key} is required"))
}

fn parse_expiry_ms(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(value)) => value
            .parse::<u64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(value.clone())),
        Some(value) => value.clone(),
        None => Value::Null,
    }
}

fn empty_access() -> Value {
    json!({
        "global": [],
        "libraries": [],
        "devices": [],
        "sessions": [],
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{native_session_snapshot, signed_out_auth_snapshot};

    #[test]
    fn signed_out_snapshot_is_explicit_for_native_clients() {
        let snapshot = signed_out_auth_snapshot();

        assert_eq!(snapshot["isAuthenticated"], false);
        assert!(snapshot["viewer"].is_null());
        assert!(snapshot["access"]["global"].as_array().is_some());
        assert!(snapshot["refreshToken"].is_null());
    }

    #[test]
    fn native_session_snapshot_keeps_refresh_token_when_allowed() {
        let snapshot = native_session_snapshot(
            &json!({
                "viewer": { "id": "user_1", "access": { "global": ["library_admin"] } },
                "session": { "id": "session_1" },
                "accessToken": "access-token",
                "refreshToken": "refresh-token",
                "accessTokenExpiresAtMs": "12345"
            }),
            true,
        )
        .expect("snapshot should be built");

        assert_eq!(snapshot.access_token, "access-token");
        assert_eq!(snapshot.refresh_token.as_deref(), Some("refresh-token"));
        assert_eq!(snapshot.auth_snapshot["refreshToken"], "refresh-token");
        assert_eq!(snapshot.auth_snapshot["accessTokenExpiresAtMs"], 12345);
        assert_eq!(
            snapshot.auth_snapshot["access"]["global"][0],
            "library_admin"
        );
    }

    #[test]
    fn native_session_snapshot_can_suppress_refresh_token() {
        let snapshot = native_session_snapshot(
            &json!({
                "viewer": { "id": "user_1" },
                "access": { "global": [] },
                "session": { "id": "session_1" },
                "accessToken": "access-token",
                "refreshToken": "refresh-token"
            }),
            false,
        )
        .expect("snapshot should be built");

        assert!(snapshot.refresh_token.is_none());
        assert!(snapshot.auth_snapshot["refreshToken"].is_null());
    }

    #[test]
    fn native_session_snapshot_requires_access_token() {
        let error =
            native_session_snapshot(&json!({}), true).expect_err("token should be required");

        assert!(error.to_string().contains("accessToken is required"));
    }
}
