use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayPreferences {
    pub display_preferences_id: String,
    pub client: String,
    pub view_type: Option<String>,
    pub sort_by: String,
    pub index_by: Option<String>,
    pub remember_indexing: bool,
    pub primary_image_height: u32,
    pub primary_image_width: u32,
    pub custom_prefs: BTreeMap<String, String>,
    pub scroll_direction: String,
    pub show_backdrop: bool,
    pub remember_sorting: bool,
    pub sort_order: String,
    pub show_sidebar: bool,
    pub updated_at_ms: u64,
}

impl DisplayPreferences {
    pub fn default_for(
        display_preferences_id: impl Into<String>,
        client: impl Into<String>,
    ) -> Self {
        let mut custom_prefs = BTreeMap::new();
        custom_prefs.insert("chromecastVersion".to_string(), "stable".to_string());
        custom_prefs.insert("skipForwardLength".to_string(), "15000".to_string());
        custom_prefs.insert("skipBackLength".to_string(), "15000".to_string());
        custom_prefs.insert("enableNextVideoInfoOverlay".to_string(), "true".to_string());
        custom_prefs.insert("dashboardTheme".to_string(), String::new());
        custom_prefs.insert("tvhome".to_string(), String::new());
        for (index, section) in [
            "smalllibrarytiles",
            "resume",
            "resumeaudio",
            "resumebook",
            "livetv",
            "nextup",
            "latestmedia",
            "none",
        ]
        .into_iter()
        .enumerate()
        {
            custom_prefs.insert(format!("homesection{index}"), section.to_string());
        }

        Self {
            display_preferences_id: display_preferences_id.into(),
            client: client.into(),
            view_type: None,
            sort_by: "SortName".to_string(),
            index_by: None,
            remember_indexing: false,
            primary_image_height: 250,
            primary_image_width: 250,
            custom_prefs,
            scroll_direction: "Horizontal".to_string(),
            show_backdrop: true,
            remember_sorting: false,
            sort_order: "Ascending".to_string(),
            show_sidebar: true,
            updated_at_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalizedItemKind {
    Movie,
    Series,
    Episode,
}

impl PersonalizedItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
            Self::Episode => "episode",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(Self::Movie),
            "series" => Some(Self::Series),
            "episode" => Some(Self::Episode),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalizedItemRef {
    pub kind: PersonalizedItemKind,
    pub item_id: String,
}

impl PersonalizedItemRef {
    pub fn parse(value: &str) -> Option<Self> {
        let (kind, item_id) = value.split_once(':')?;
        let kind = PersonalizedItemKind::parse(kind)?;
        let item_id = item_id.trim();
        if item_id.is_empty() {
            return None;
        }
        Some(Self {
            kind,
            item_id: item_id.to_string(),
        })
    }

    pub fn item_ref(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.item_id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UserItemData {
    pub item_ref: String,
    pub item_kind: PersonalizedItemKind,
    pub item_id: String,
    pub is_favorite: bool,
    pub personal_rating: Option<f64>,
    pub played: bool,
    pub play_count: u32,
    pub last_played_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}
