//! `plugin.json`, the first thing VOLT reads in a plugin's zip.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The only format there is so far.
pub const PACKAGE_FORMAT: u32 = 1;

/// Text in one language, or in several: `{"en": "Requests", "de": "Wünsche"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PluginText {
    One(String),
    Many(BTreeMap<String, String>),
}

impl Default for PluginText {
    fn default() -> Self {
        Self::One(String::new())
    }
}

impl PluginText {
    /// The words for `language`, such as `pt-BR`. Falls back to English, then to any.
    pub fn in_language(&self, language: &str) -> &str {
        let texts = match self {
            Self::One(text) => return text,
            Self::Many(texts) => texts,
        };
        let main = |code: &str| code.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        texts
            .get(language)
            .or_else(|| texts.iter().find(|(code, _)| main(code) == main(language)).map(|(_, text)| text))
            .or_else(|| texts.get("en"))
            .or_else(|| texts.values().next())
            .map_or("", String::as_str)
    }

    pub fn all(&self) -> Vec<&str> {
        match self {
            Self::One(text) => vec![text],
            Self::Many(texts) => texts.values().map(String::as_str).collect(),
        }
    }
}

/// What a plugin may ask VOLT for. The owner sees this list before installing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Look movies and shows up where VOLT gets its details from.
    Titles,
    /// Find out which titles are in the libraries, and who can see them.
    Library,
    /// Names of the people who have an account.
    People,
    /// Send messages to people's notifications.
    Notifications,
    /// Contact services on the internet.
    Internet,
    /// Contact other devices in the home, and programs on the server itself.
    HomeNetwork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageHome {
    /// In the player, for everybody.
    Player,
    /// In server admin, for the owner.
    Admin,
}

/// An offer below the results of a search in the player. It opens the page with `q` set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchOffer {
    pub text: PluginText,
    pub button: PluginText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPage {
    pub id: String,
    #[serde(rename = "where")]
    pub home: PageHome,
    pub title: PluginText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchOffer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageManifest {
    /// The format of this file, [`PACKAGE_FORMAT`].
    pub plugin: u32,
    pub id: String,
    pub name: PluginText,
    pub version: String,
    #[serde(default)]
    pub description: PluginText,
    #[serde(default)]
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub pages: Vec<PluginPage>,
    /// How often VOLT lets the plugin do background work. Never when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_seconds: Option<u32>,
}

impl PackageManifest {
    pub fn page(&self, id: &str) -> Option<&PluginPage> {
        self.pages.iter().find(|page| page.id == id)
    }

    pub fn may(&self, permission: Permission) -> bool {
        self.permissions.contains(&permission)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_falls_back_to_a_language_people_can_read() {
        let text: PluginText = serde_json::from_str(r#"{"en":"Requests","de":"Wünsche","pt-BR":"Pedidos"}"#).unwrap();
        for (language, expected) in
            [("de", "Wünsche"), ("de-AT", "Wünsche"), ("pt-BR", "Pedidos"), ("pt", "Pedidos"), ("fr", "Requests"), ("", "Requests")]
        {
            assert_eq!(text.in_language(language), expected, "{language}");
        }
        assert_eq!(PluginText::One("Plain".into()).in_language("de"), "Plain");
    }
}
