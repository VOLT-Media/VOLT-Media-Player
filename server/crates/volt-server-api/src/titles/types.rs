use async_graphql::{Enum, InputObject, SimpleObject};
use volt_server_core::app::{
    AdminTitle, MetadataSources, PersonDetails, PersonTitleDetails, locked_field_names,
};
use volt_server_core::metadata::artwork_cache::{ArtworkVariant, ProviderArtwork};
use volt_server_core::metadata::model::{TitleKind, TitleMatch, TitlePin, TitleRef};
use volt_server_core::metadata::people_search::PersonMatch;
use volt_server_core::metadata::title_store::{AdminTitlePage, AdminTitleRow, TitleCredit};
use volt_server_core::metadata::tmdb::TmdbKeySource;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum TitleKindType {
    Movie,
    Series,
}

impl From<TitleKind> for TitleKindType {
    fn from(kind: TitleKind) -> Self {
        match kind {
            TitleKind::Movie => Self::Movie,
            TitleKind::Series => Self::Series,
        }
    }
}

impl From<TitleKindType> for TitleKind {
    fn from(kind: TitleKindType) -> Self {
        match kind {
            TitleKindType::Movie => Self::Movie,
            TitleKindType::Series => Self::Series,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum ArtworkSlotType {
    Poster,
    Background,
}

impl From<ArtworkSlotType> for ArtworkVariant {
    fn from(slot: ArtworkSlotType) -> Self {
        match slot {
            ArtworkSlotType::Poster => Self::Poster,
            ArtworkSlotType::Background => Self::Background,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AdminTitlesInput {
    pub search: Option<String>,
    pub library_id: Option<String>,
    pub kind: Option<TitleKindType>,
    /// Only titles without details from a metadata source.
    #[graphql(default)]
    pub needs_match: bool,
    #[graphql(default = 50)]
    pub limit: u32,
    #[graphql(default)]
    pub offset: u32,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AdminTitleRowType {
    pub kind: TitleKindType,
    pub id: String,
    pub library_id: String,
    pub library_name: String,
    pub title: String,
    pub year: Option<u16>,
    pub poster_url: Option<String>,
    /// Where the details came from. Null when nothing matched.
    pub provider: Option<String>,
    pub uses_file_details: bool,
}

impl From<AdminTitleRow> for AdminTitleRowType {
    fn from(row: AdminTitleRow) -> Self {
        Self {
            kind: row.kind.into(),
            id: row.id,
            library_id: row.library_id.to_string(),
            library_name: row.library_name,
            title: row.title,
            year: row.year,
            poster_url: row.poster_url,
            provider: row.provider,
            uses_file_details: row.uses_file_details,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AdminTitlePageType {
    pub total: u64,
    pub items: Vec<AdminTitleRowType>,
}

impl From<AdminTitlePage> for AdminTitlePageType {
    fn from(page: AdminTitlePage) -> Self {
        Self {
            total: page.total,
            items: page.items.into_iter().map(Into::into).collect(),
        }
    }
}

/// An id at a metadata source, such as `tmdb` and `603`.
#[derive(Debug, Clone, SimpleObject)]
pub struct TitleReferenceType {
    pub namespace: String,
    pub value: String,
}

impl From<TitleRef> for TitleReferenceType {
    fn from(reference: TitleRef) -> Self {
        Self {
            namespace: reference.namespace,
            value: reference.value,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct TitleReferenceInput {
    pub namespace: String,
    pub value: String,
}

impl From<TitleReferenceInput> for TitleRef {
    fn from(reference: TitleReferenceInput) -> Self {
        Self::new(reference.namespace, reference.value)
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct AdminTitleType {
    pub kind: TitleKindType,
    pub id: String,
    pub library_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    pub genres: Vec<String>,
    pub poster_url: Option<String>,
    pub background_url: Option<String>,
    pub provider: Option<String>,
    pub references: Vec<TitleReferenceType>,
    /// An admin chose the match, so refreshes keep it.
    pub match_is_fixed: bool,
    pub uses_file_details: bool,
    /// Details an admin changed, which refreshes keep.
    pub edited_fields: Vec<String>,
    pub files: Vec<String>,
    pub file_count: usize,
    pub suggested_search: String,
    pub suggested_year: Option<u16>,
}

impl From<AdminTitle> for AdminTitleType {
    fn from(title: AdminTitle) -> Self {
        Self {
            kind: title.kind.into(),
            edited_fields: locked_field_names(&title.fixes),
            match_is_fixed: title.fixes.pin.is_some(),
            uses_file_details: title.fixes.pin == Some(TitlePin::FileDetails),
            background_url: volt_server_core::metadata::artwork_cache::background_url(
                title.poster_url.as_deref(),
            ),
            id: title.id,
            library_id: title.library_id.to_string(),
            title: title.title,
            sort_title: title.sort_title,
            summary: title.summary,
            year: title.year,
            genres: title.genres,
            poster_url: title.poster_url,
            provider: title.provider,
            references: title.references.into_iter().map(Into::into).collect(),
            files: title.files,
            file_count: title.file_count,
            suggested_search: title.suggested_search,
            suggested_year: title.suggested_year,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct TitleMatchType {
    pub reference: TitleReferenceType,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<u16>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
}

impl From<TitleMatch> for TitleMatchType {
    fn from(found: TitleMatch) -> Self {
        Self {
            reference: found.reference.into(),
            title: found.title,
            original_title: found.original_title,
            year: found.year,
            overview: found.overview,
            poster_url: found.poster_url,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ArtworkOptionType {
    pub slot: ArtworkSlotType,
    pub url: String,
    /// A small version to show in a list.
    pub preview_url: String,
    pub language: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl From<ProviderArtwork> for ArtworkOptionType {
    fn from(artwork: ProviderArtwork) -> Self {
        let slot = if artwork.kind == "background" {
            ArtworkSlotType::Background
        } else {
            ArtworkSlotType::Poster
        };
        Self {
            slot,
            preview_url: artwork.url.replace("/original/", "/w342/"),
            url: artwork.url,
            language: artwork.language,
            width: artwork.width.and_then(|size| u32::try_from(size).ok()),
            height: artwork.height.and_then(|size| u32::try_from(size).ok()),
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct UpdateTitleDetailsInput {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    /// Only films have editable genres. Null keeps them.
    pub genres: Option<Vec<String>>,
}

/// Where the TMDB key in use comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum TmdbKeySourceType {
    /// Set on the server's machine, so it cannot be changed here.
    Environment,
    /// Entered on the admin page.
    Saved,
    /// Part of this VOLT release.
    BuiltIn,
}

impl From<TmdbKeySource> for TmdbKeySourceType {
    fn from(source: TmdbKeySource) -> Self {
        match source {
            TmdbKeySource::Environment => Self::Environment,
            TmdbKeySource::Settings => Self::Saved,
            TmdbKeySource::BuiltIn => Self::BuiltIn,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct MetadataSourcesType {
    pub smg_configured: bool,
    pub smg_ready: bool,
    pub smg_message: String,
    pub tmdb_ready: bool,
    pub tmdb_key_source: Option<TmdbKeySourceType>,
}

impl From<MetadataSources> for MetadataSourcesType {
    fn from(sources: MetadataSources) -> Self {
        Self {
            smg_configured: sources.smg_configured(),
            smg_ready: sources.smg_ready(),
            tmdb_ready: sources.tmdb_key.is_some(),
            tmdb_key_source: sources.tmdb_key.map(Into::into),
            smg_message: sources.smg.message,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum CreditKindType {
    Cast,
    Crew,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct CreditPersonType {
    pub id: String,
    pub name: String,
    pub photo_url: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct TitleCreditType {
    pub person: CreditPersonType,
    pub kind: CreditKindType,
    pub character: Option<String>,
    pub job: Option<String>,
    pub position: u32,
}

/// A person found by name.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PersonMatchType {
    pub id: String,
    pub name: String,
    pub photo_url: Option<String>,
    /// How many titles of theirs the caller may watch.
    pub title_count: u32,
}

impl From<PersonMatch> for PersonMatchType {
    fn from(person: PersonMatch) -> Self {
        Self {
            photo_url: photo_url(&person.id, person.has_photo),
            id: person.id,
            name: person.name,
            title_count: person.title_count,
        }
    }
}

fn photo_url(id: &str, has_photo: bool) -> Option<String> {
    has_photo.then(|| format!("/artwork/person/{id}"))
}

impl From<TitleCredit> for TitleCreditType {
    fn from(credit: TitleCredit) -> Self {
        Self {
            person: CreditPersonType {
                photo_url: photo_url(&credit.person.id, credit.person.profile_path.is_some()),
                id: credit.person.id,
                name: credit.person.name,
            },
            kind: if credit.cast {
                CreditKindType::Cast
            } else {
                CreditKindType::Crew
            },
            character: credit.character,
            job: credit.job,
            position: credit.position,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PersonTitleType {
    pub item_kind: TitleKindType,
    pub item_id: String,
    pub title: String,
    pub year: Option<u16>,
    pub poster_url: Option<String>,
    pub character: Option<String>,
    pub job: Option<String>,
    pub library_slug: String,
    pub title_slug: String,
}

impl From<PersonTitleDetails> for PersonTitleType {
    fn from(title: PersonTitleDetails) -> Self {
        Self {
            item_kind: title.kind.into(),
            item_id: title.id,
            title: title.title,
            year: title.year,
            poster_url: title.poster_url,
            character: title.character,
            job: title.job,
            library_slug: title.library_slug,
            title_slug: title.title_slug,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PersonType {
    pub id: String,
    pub name: String,
    pub biography: Option<String>,
    pub photo_url: Option<String>,
    pub birthday: Option<String>,
    pub deathday: Option<String>,
    pub birthplace: Option<String>,
    /// Titles in this library that the viewer may watch, newest first.
    pub titles: Vec<PersonTitleType>,
}

impl From<PersonDetails> for PersonType {
    fn from(details: PersonDetails) -> Self {
        let person = details.person;
        Self {
            photo_url: photo_url(&person.id, person.profile_path.is_some()),
            id: person.id,
            name: person.name,
            biography: person.biography,
            birthday: person.birthday,
            deathday: person.deathday,
            birthplace: person.birthplace,
            titles: details.titles.into_iter().map(Into::into).collect(),
        }
    }
}
