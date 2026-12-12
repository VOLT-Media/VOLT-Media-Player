use volt_model::library::MetadataExternalRef;

#[derive(Debug, Clone)]
pub struct ConfigureLibraryRoot {
    pub id: Option<volt_model::identity::ids::LibraryId>,
    pub name: String,
    pub collection_type: Option<String>,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddLibraryRoot {
    pub name: String,
    pub path: String,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddLibraryRootPath {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveLibraryRoot {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveLibraryRootPath {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameLibraryRoot {
    pub name: String,
    pub new_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateLibraryRootPath {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateLibraryRootCollectionType {
    pub root_id: volt_model::identity::ids::LibraryId,
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateLibraryRootEnabled {
    pub root_id: volt_model::identity::ids::LibraryId,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateMovieMetadata {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub genres: Option<Vec<String>>,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateSeriesMetadata {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub first_aired_on: Option<String>,
    pub image_url: Option<String>,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateSeasonMetadata {
    pub title: Option<String>,
    pub season_number: Option<u32>,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateEpisodeMetadata {
    pub title: String,
    pub summary: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub aired_on: Option<String>,
    pub external_refs: Vec<MetadataExternalRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddLibraryRootPathOutcome {
    AlreadyPresent,
    NotFound,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameLibraryRootOutcome<T> {
    Renamed(T),
    NotFound,
    Conflict,
}

impl<T> RenameLibraryRootOutcome<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> RenameLibraryRootOutcome<U> {
        match self {
            Self::Renamed(value) => RenameLibraryRootOutcome::Renamed(f(value)),
            Self::NotFound => RenameLibraryRootOutcome::NotFound,
            Self::Conflict => RenameLibraryRootOutcome::Conflict,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateLibraryRootPathOutcome<T> {
    Updated(T),
    NotFound,
    Conflict,
}

impl<T> UpdateLibraryRootPathOutcome<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> UpdateLibraryRootPathOutcome<U> {
        match self {
            Self::Updated(value) => UpdateLibraryRootPathOutcome::Updated(f(value)),
            Self::NotFound => UpdateLibraryRootPathOutcome::NotFound,
            Self::Conflict => UpdateLibraryRootPathOutcome::Conflict,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateLibraryRootCollectionTypeOutcome<T> {
    Updated(T),
    NotFound,
}

impl<T> UpdateLibraryRootCollectionTypeOutcome<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> UpdateLibraryRootCollectionTypeOutcome<U> {
        match self {
            Self::Updated(value) => UpdateLibraryRootCollectionTypeOutcome::Updated(f(value)),
            Self::NotFound => UpdateLibraryRootCollectionTypeOutcome::NotFound,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateLibraryRootEnabledOutcome<T> {
    Updated(T),
    NotFound,
}

impl<T> UpdateLibraryRootEnabledOutcome<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> UpdateLibraryRootEnabledOutcome<U> {
        match self {
            Self::Updated(value) => UpdateLibraryRootEnabledOutcome::Updated(f(value)),
            Self::NotFound => UpdateLibraryRootEnabledOutcome::NotFound,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveLibraryRootPathOutcome<T> {
    Removed(T),
    NotFound,
    NotPresent,
}

impl<T> RemoveLibraryRootPathOutcome<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> RemoveLibraryRootPathOutcome<U> {
        match self {
            Self::Removed(value) => RemoveLibraryRootPathOutcome::Removed(f(value)),
            Self::NotFound => RemoveLibraryRootPathOutcome::NotFound,
            Self::NotPresent => RemoveLibraryRootPathOutcome::NotPresent,
        }
    }
}
