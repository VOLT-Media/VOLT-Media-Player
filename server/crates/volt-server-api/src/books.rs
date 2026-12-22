use crate::context::{app_context, request_actor};
use crate::long::Long;
use crate::schema::{ApiState, is_away_from_home};
use async_graphql::{Context, Enum, InputObject, Object, Result, SimpleObject};
use axum::{
    extract::{ConnectInfo, Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::net::SocketAddr;
use tower_http::services::ServeFile;
use uuid::Uuid;
use volt_server_core::app::books::{BookAsset, SaveBookProgress};
use volt_server_core::books::{BookFormat, BookProgress, OpenedBook, ShelvedBook};

/// Pages come from files somebody downloaded. They may show their own pictures, styles
/// and fonts, but never run a script, load anything from elsewhere or leave the reader.
const PAGE_POLICY: &str = "default-src 'none'; img-src 'self' data:; media-src 'self'; \
    style-src 'self' 'unsafe-inline'; font-src 'self' data:; form-action 'none'; \
    frame-ancestors 'self'; sandbox allow-same-origin";

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
#[graphql(name = "BookFormat")]
pub enum BookFormatType {
    Audio,
    Epub,
    Pdf,
    Comic,
}

impl From<BookFormat> for BookFormatType {
    fn from(value: BookFormat) -> Self {
        match value {
            BookFormat::Audio => Self::Audio,
            BookFormat::Epub => Self::Epub,
            BookFormat::Pdf => Self::Pdf,
            BookFormat::Comic => Self::Comic,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "Book")]
pub struct BookType {
    id: String,
    format: BookFormatType,
    title: String,
    author: String,
    narrator: Option<String>,
    series: Option<String>,
    series_position: Option<String>,
    description: Option<String>,
    year: Option<i32>,
    cover_url: Option<String>,
    library_name: String,
    duration_ms: Option<i64>,
    progress: Option<BookProgressType>,
}

#[derive(SimpleObject)]
#[graphql(name = "BookProgress")]
pub struct BookProgressType {
    locator: String,
    fraction: f64,
    finished: bool,
    speed: Option<f64>,
    updated_at_ms: Long<i64>,
}

#[derive(SimpleObject)]
pub struct BookPart {
    id: String,
    title: String,
    duration_ms: Option<i64>,
    url: String,
}

#[derive(SimpleObject)]
pub struct BookChapter {
    title: String,
    part: usize,
    start_ms: i64,
}

#[derive(SimpleObject)]
pub struct BookSection {
    url: String,
    weight: u64,
}

#[derive(SimpleObject)]
pub struct BookContentsEntry {
    title: String,
    section: usize,
    fragment: Option<String>,
    depth: usize,
}

#[derive(SimpleObject)]
#[graphql(name = "OpenedBook")]
pub struct OpenedBookType {
    book: BookType,
    parts: Vec<BookPart>,
    chapters: Vec<BookChapter>,
    sections: Vec<BookSection>,
    contents: Vec<BookContentsEntry>,
}

#[derive(SimpleObject)]
pub struct InventoryBook {
    id: String,
    title: String,
    author: String,
    format: BookFormatType,
    files: usize,
}

#[derive(InputObject)]
pub struct SaveBookProgressInput {
    book_id: String,
    locator: String,
    fraction: f64,
    finished: bool,
    speed: Option<f64>,
}

impl From<BookProgress> for BookProgressType {
    fn from(value: BookProgress) -> Self {
        Self {
            locator: value.locator,
            fraction: value.fraction,
            finished: value.finished,
            speed: value.speed,
            updated_at_ms: Long(value.updated_at_ms),
        }
    }
}

impl From<ShelvedBook> for BookType {
    fn from(value: ShelvedBook) -> Self {
        let book = value.book;
        let durations = book.parts.iter().map(|part| part.duration_ms);
        Self {
            duration_ms: durations.sum(),
            id: book.id,
            format: book.format.into(),
            title: book.title,
            author: book.author,
            narrator: book.narrator,
            series: book.series,
            series_position: book.series_position,
            description: book.description,
            year: book.year,
            cover_url: book.cover_url,
            library_name: value.library_name,
            progress: value.progress.map(Into::into),
        }
    }
}

impl From<OpenedBook> for OpenedBookType {
    fn from(value: OpenedBook) -> Self {
        Self {
            parts: value
                .shelved
                .book
                .parts
                .iter()
                .map(|part| BookPart {
                    id: part.id.clone(),
                    title: part.title.clone(),
                    duration_ms: part.duration_ms,
                    url: part.url.clone(),
                })
                .collect(),
            book: value.shelved.into(),
            chapters: value
                .chapters
                .into_iter()
                .map(|c| BookChapter { title: c.title, part: c.part, start_ms: c.start_ms })
                .collect(),
            sections: value
                .sections
                .into_iter()
                .map(|s| BookSection { url: s.url, weight: s.weight })
                .collect(),
            contents: value
                .contents
                .into_iter()
                .map(|e| BookContentsEntry {
                    title: e.title,
                    section: e.section,
                    fragment: e.fragment,
                    depth: e.depth,
                })
                .collect(),
        }
    }
}

#[derive(Default)]
pub struct BookQuery;

#[Object]
impl BookQuery {
    /// Every book and audiobook this account may open. With `started`, only the ones
    /// this person is in the middle of, last opened first.
    async fn books(&self, ctx: &Context<'_>, #[graphql(default)] started: bool) -> Result<Vec<BookType>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let mut books = tokio::task::spawn_blocking(move || app.books(&actor)).await??;
        if started {
            books.retain(|item| item.progress.as_ref().is_some_and(|p| !p.finished));
            books.sort_by_key(|item| std::cmp::Reverse(item.progress.as_ref().map(|p| p.updated_at_ms)));
        }
        Ok(books.into_iter().map(Into::into).collect())
    }

    async fn book(&self, ctx: &Context<'_>, id: String) -> Result<OpenedBookType> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        Ok(tokio::task::spawn_blocking(move || app.open_book(&actor, &id)).await??.into())
    }

    async fn library_books(&self, ctx: &Context<'_>, root_id: String) -> Result<Vec<InventoryBook>> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let root = root_id.parse()?;
        let books = tokio::task::spawn_blocking(move || app.library_book_inventory(&actor, root)).await??;
        Ok(books
            .into_iter()
            .map(|book| InventoryBook {
                files: book.parts.len(),
                id: book.id,
                title: book.title,
                author: book.author,
                format: book.format.into(),
            })
            .collect())
    }
}

#[derive(Default)]
pub struct BookMutation;

#[Object]
impl BookMutation {
    async fn save_book_progress(
        &self,
        ctx: &Context<'_>,
        input: SaveBookProgressInput,
    ) -> Result<BookProgressType> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        let input = SaveBookProgress {
            book_id: input.book_id,
            locator: input.locator,
            fraction: input.fraction,
            finished: input.finished,
            speed: input.speed,
        };
        Ok(tokio::task::spawn_blocking(move || app.save_book_progress(&actor, input)).await??.into())
    }

    /// Starts a book from the beginning and takes it off the list of started ones.
    async fn forget_book_progress(&self, ctx: &Context<'_>, book_id: String) -> Result<bool> {
        let app = app_context(ctx).app.clone();
        let actor = request_actor(ctx).clone();
        tokio::task::spawn_blocking(move || app.forget_book_progress(&actor, &book_id)).await??;
        Ok(true)
    }
}

pub async fn file(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((ticket, asset)): Path<(Uuid, String)>,
    request: Request,
) -> Response {
    let app = state.app.clone();
    let found = tokio::task::spawn_blocking(move || app.book_asset(ticket, &asset, is_away_from_home(peer)));
    respond(found.await, request).await
}

pub async fn page(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((ticket, asset, name)): Path<(Uuid, String, String)>,
    request: Request,
) -> Response {
    let app = state.app.clone();
    let found =
        tokio::task::spawn_blocking(move || app.book_page(ticket, &asset, &name, is_away_from_home(peer)));
    respond(found.await, request).await
}

async fn respond(
    found: std::result::Result<anyhow::Result<BookAsset>, tokio::task::JoinError>,
    request: Request,
) -> Response {
    let mut response = match found {
        Ok(Ok(BookAsset::Bytes(kind, bytes))) => ([(header::CONTENT_TYPE, kind)], bytes).into_response(),
        Ok(Ok(BookAsset::File(path))) => {
            let audiobook = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("m4b"));
            let Ok(response) = ServeFile::new(path).try_call(request).await else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let mut response = response.into_response();
            if audiobook {
                // Some browsers refuse the name-based type of these files.
                response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mp4"));
            }
            response
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let headers = response.headers_mut();
    // The address holds a private ticket, so only this browser may keep a copy.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(PAGE_POLICY));
    response
}
