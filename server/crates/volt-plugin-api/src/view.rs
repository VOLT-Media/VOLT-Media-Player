//! What a plugin's page says. VOLT draws it, so every plugin looks like the rest of VOLT and
//! works with a TV remote, and no code of a plugin ever runs in the player.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Neutral,
    Good,
    Warning,
    Bad,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intro: Option<String>,
    /// A search box. What people type comes back as `query.q`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchBox>,
    pub sections: Vec<Section>,
    /// How often an open page is read again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_seconds: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchBox {
    /// Read out by screen readers.
    pub label: String,
    pub placeholder: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Section {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<Label>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switch: Option<Switch>,
    pub items: Vec<Item>,
    /// Shown instead of the items when there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Label {
    pub text: String,
    pub tone: Tone,
}

/// Turning it on or off runs `action` with `values.on`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Switch {
    pub label: String,
    pub on: bool,
    pub action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<Label>,
    pub text: Vec<String>,
    /// Leaves room for a poster, even when there is none.
    pub poster: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster_url: Option<String>,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStyle {
    #[default]
    Secondary,
    Primary,
    Danger,
}

/// A button. It opens a title, shows a form, or runs `action`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    pub label: String,
    /// The whole meaning, for screen readers: "Ask for Dune".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub style: ActionStyle,
    /// `movie:<id>` or `series:<id>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub values: Value,
}

/// A dialog. Without fields it asks for a confirmation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Form {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub fields: Vec<Field>,
    pub submit: String,
    pub danger: bool,
    pub action: String,
    /// Sent along with what people enter.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub values: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    #[default]
    Text,
    LongText,
    Secret,
    Address,
    Choice,
    Tick,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub name: String,
    pub kind: FieldKind,
    pub label: String,
    /// Text, or true or false for a tick.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// What an action answers with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionResult {
    /// Said once, above the page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// The next step, in the same dialog.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    /// The page as it is now. Filled in by VOLT.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
}

impl View {
    /// Drops addresses that a page must not load.
    pub fn sanitized(mut self) -> Self {
        for item in self.sections.iter_mut().flat_map(|section| &mut section.items) {
            item.poster_url = item.poster_url.take().filter(|url| url.starts_with("https://") || is_local_path(url));
            for action in &mut item.actions {
                action.open_title = action.open_title.take().filter(|item| is_title(item));
            }
        }
        self
    }
}

fn is_local_path(url: &str) -> bool {
    url.starts_with("/artwork/") && !url.contains("..")
}

pub fn is_title(item: &str) -> bool {
    item.split_once(':').is_some_and(|(kind, id)| {
        matches!(kind, "movie" | "series")
            && !id.is_empty()
            && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn pages_cannot_load_or_open_anything_else() {
        let view: View = serde_json::from_value(json!({ "title": "A", "sections": [{ "items": [
            { "title": "ok", "poster_url": "https://example.com/a.jpg", "actions": [{ "label": "Watch", "open_title": "movie:0-a" }] },
            { "title": "bad", "poster_url": "javascript:alert(1)", "actions": [{ "label": "Watch", "open_title": "../../admin" }] },
            { "title": "home", "poster_url": "http://192.168.1.1/off" },
        ] }] }))
        .unwrap();
        let items = &view.sanitized().sections[0].items;
        assert!(items[0].poster_url.is_some() && items[0].actions[0].open_title.is_some());
        assert!(items[1].poster_url.is_none() && items[1].actions[0].open_title.is_none());
        assert!(items[2].poster_url.is_none());
    }
}
