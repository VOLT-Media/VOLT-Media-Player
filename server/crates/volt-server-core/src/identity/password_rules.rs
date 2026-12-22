//! What a new password must look like, wherever it is set.

use super::model::{AccountValidationError, MIN_SELF_SERVICE_PASSWORD_CHARS};

/// Well-known passwords of at least eight characters, sorted, in lower case. Taken
/// from the zxcvbn list, plus a few obvious ones for a media server.
const COMMON_PASSWORDS: &str = include_str!("common_passwords.txt");

/// Refuses short passwords and those anybody would try first.
pub(crate) fn check_new_password(
    password: &str,
    username: &str,
) -> Result<(), AccountValidationError> {
    if password.chars().count() < MIN_SELF_SERVICE_PASSWORD_CHARS {
        return Err(AccountValidationError::PasswordTooShort);
    }
    if is_easy_to_guess(password, username) {
        return Err(AccountValidationError::PasswordTooCommon);
    }
    Ok(())
}

fn is_easy_to_guess(password: &str, username: &str) -> bool {
    let password = password.trim().to_lowercase();
    let mut characters = password.chars();
    let first = characters.next();
    characters.all(|character| Some(character) == first)
        || password == username.trim().to_lowercase()
        || COMMON_PASSWORDS.lines().any(|common| common == password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_passwords_everyone_tries_first_are_refused() {
        for password in ["password", "Password1", "12345678", "QWERTYUIOP", "zzzzzzzzzz", "Olga-Petrova"] {
            assert_eq!(
                check_new_password(password, "olga-petrova"),
                Err(AccountValidationError::PasswordTooCommon),
                "{password}"
            );
        }
        assert_eq!(
            check_new_password("short", "olga"),
            Err(AccountValidationError::PasswordTooShort)
        );
    }

    #[test]
    fn ordinary_passwords_are_accepted() {
        for password in ["correct-horse-9", "secret-password", "ünïcödé-ok", "olga-petrova-2"] {
            assert_eq!(check_new_password(password, "olga-petrova"), Ok(()), "{password}");
        }
    }
}
