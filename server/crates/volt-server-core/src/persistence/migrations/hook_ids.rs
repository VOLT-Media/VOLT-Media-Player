#![allow(dead_code)]

pub(crate) fn validate_migration_hook_id(hook_id: &str) -> Result<(), String> {
    if hook_id.is_empty() {
        return Err("migration hook id must not be empty".to_string());
    }
    if hook_id
        .chars()
        .all(|value| value.is_ascii_lowercase() || value.is_ascii_digit() || value == '_')
    {
        Ok(())
    } else {
        Err(format!(
            "migration hook id '{hook_id}' must use lowercase ASCII, digits, and underscores"
        ))
    }
}
