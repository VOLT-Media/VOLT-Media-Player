use anyhow::{Result, bail};
use url::Url;
use volt_model::identity::ids::LibraryId;

use crate::authz::model::ActorContext;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime};

use super::App;

#[derive(Debug, Clone)]
pub struct ExternalVideo {
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub thumbnail_url: String,
}

const MAX_VIDEOS: usize = 500;

fn valid_youtube_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn youtube_video_id(input: &str) -> Result<String> {
    let url = Url::parse(input.trim())?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        bail!("Enter a YouTube video link.");
    }
    let candidate = match url.host_str() {
        Some("youtu.be") => url.path().strip_prefix('/').map(str::to_owned),
        Some("youtube.com" | "www.youtube.com" | "m.youtube.com") if url.path() == "/watch" => url
            .query_pairs()
            .find(|(key, _)| key == "v")
            .map(|(_, value)| value.into_owned()),
        Some("youtube.com" | "www.youtube.com" | "m.youtube.com") => {
            ["/shorts/", "/live/", "/embed/"]
                .iter()
                .find_map(|prefix| url.path().strip_prefix(*prefix).map(str::to_owned))
        }
        _ => None,
    };
    match candidate.filter(|id| valid_youtube_id(id)) {
        Some(id) => Ok(id),
        None => bail!("Enter a link to an individual YouTube video."),
    }
}

#[derive(Default, serde::Deserialize)]
struct YoutubeMetadata {
    title: Option<String>,
    author_name: Option<String>,
    thumbnail_url: Option<String>,
}

fn fallback_thumbnail(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")
}

fn metadata_text(value: Option<String>, limit: usize) -> Option<String> {
    let value = value?;
    let text: String = value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect();
    (!text.is_empty()).then_some(text)
}

async fn fetch_metadata(endpoint: &str, id: &str) -> Option<YoutubeMetadata> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    client
        .get(endpoint)
        .query(&[
            ("url", format!("https://www.youtube.com/watch?v={id}")),
            ("format", "json".to_owned()),
        ])
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
}

fn video_metadata(id: String, title: &str, metadata: Option<YoutubeMetadata>) -> ExternalVideo {
    let YoutubeMetadata {
        title: fetched,
        author_name,
        thumbnail_url,
    } = metadata.unwrap_or_default();
    let thumbnail_url = thumbnail_url
        .filter(|value| {
            Url::parse(value).is_ok_and(|url| {
                url.scheme() == "https"
                    && matches!(url.host_str(), Some("i.ytimg.com" | "img.youtube.com"))
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port().is_none()
            })
        })
        .unwrap_or_else(|| fallback_thumbnail(&id));
    let title = if title.is_empty() {
        metadata_text(fetched, 160).unwrap_or_else(|| format!("YouTube video {id}"))
    } else {
        title.to_owned()
    };
    ExternalVideo {
        id,
        title,
        thumbnail_url,
        channel: metadata_text(author_name, 160),
    }
}

impl App {
    pub fn library_external_videos(
        &self,
        actor: &ActorContext,
        root_id: LibraryId,
    ) -> Result<Vec<ExternalVideo>> {
        if self.authz.can_browse_library(actor, root_id).is_err()
            || !self.account_age_group(actor)?.allows(None)
        {
            return Ok(Vec::new());
        }
        let store = self.datastore.datastore();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.read_exec(),
                "SELECT v.video_id, v.title, v.channel, v.thumbnail_url FROM library_external_videos v
                 INNER JOIN library_roots r ON r.library_root_id = v.library_root_id
                 WHERE v.library_root_id = {} AND r.collection_type IN ('other', 'youtube') AND r.enabled
                 ORDER BY LOWER(v.title), v.video_id",
                &[SqlArg::Text(root_id.to_string())],
            )
            .await?;
            rows.iter()
                .map(|row| {
                    let id = row.text("video_id")?;
                    Ok(ExternalVideo {
                        thumbnail_url: row
                            .opt_text("thumbnail_url")?
                            .unwrap_or_else(|| fallback_thumbnail(&id)),
                        channel: row.opt_text("channel")?,
                        id,
                        title: row.text("title")?,
                    })
                })
                .collect()
        })
    }

    pub async fn add_library_youtube_video(
        &self,
        actor: &ActorContext,
        root_id: LibraryId,
        title: &str,
        url: &str,
    ) -> Result<ExternalVideo> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let title = title.trim();
        if title.chars().count() > 160 || title.chars().any(char::is_control) {
            bail!("Enter a video title of at most 160 characters.");
        }
        let id = youtube_video_id(url)?;
        let metadata = fetch_metadata("https://www.youtube.com/oembed", &id).await;
        let video = video_metadata(id, title, metadata);
        let store = self.datastore.datastore();
        SqlRuntime::run_in_transaction(&store, "add_library_youtube_video", |tx| {
            let args = [
                SqlArg::Text(video.id.clone()),
                SqlArg::Text(video.title.clone()),
                SqlArg::OptText(video.channel.clone()),
                SqlArg::Text(video.thumbnail_url.clone()),
                SqlArg::Text(root_id.to_string()),
                SqlArg::Text(root_id.to_string()),
            ];
            Box::pin(async move {
                let inserted = SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "INSERT INTO library_external_videos (library_root_id, video_id, title, channel, thumbnail_url)
                     SELECT library_root_id, {}, {}, {}, {} FROM library_roots
                     WHERE library_root_id = {} AND collection_type IN ('other', 'youtube') AND enabled
                     AND (SELECT COUNT(*) FROM library_external_videos WHERE library_root_id = {}) < 500
                     ON CONFLICT (library_root_id, video_id) DO NOTHING",
                    &args,
                ).await?;
                if inserted != 1 {
                    bail!("The video is already added, this is not an enabled YouTube or Other library, or the library has reached its {MAX_VIDEOS}-video limit.");
                }
                Ok(())
            })
        }).await?;
        Ok(video)
    }

    pub fn remove_library_youtube_video(
        &self,
        actor: &ActorContext,
        root_id: LibraryId,
        video_id: &str,
    ) -> Result<bool> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        if !valid_youtube_id(video_id) {
            bail!("Invalid YouTube video ID.");
        }
        let store = self.datastore.datastore();
        let video_id = video_id.to_owned();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&store, "remove_library_youtube_video", move |tx| {
                let args = [
                    SqlArg::Text(root_id.to_string()), SqlArg::Text(video_id.clone()),
                    SqlArg::Text(root_id.to_string()),
                ];
                Box::pin(async move {
                    let deleted = SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "DELETE FROM library_external_videos WHERE library_root_id = {} AND video_id = {}
                         AND EXISTS (SELECT 1 FROM library_roots WHERE library_root_id = {} AND collection_type IN ('other', 'youtube'))",
                        &args,
                    ).await?;
                    Ok(deleted == 1)
                })
            }).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::youtube_video_id;

    #[tokio::test]
    async fn imports_oembed_metadata_and_preserves_a_custom_title() {
        use axum::{Json, Router, routing::get};
        let app = Router::new().route(
            "/oembed",
            get(
                |axum::extract::Query(query): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| async move {
                    assert_eq!(query["url"], "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
                    Json(serde_json::json!({
                        "title": "Public title",
                        "author_name": "Example channel",
                        "thumbnail_url": "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg"
                    }))
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/oembed", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        for (custom, expected) in [("", "Public title"), ("My title", "My title")] {
            let id = "dQw4w9WgXcQ";
            let metadata = super::fetch_metadata(&endpoint, id).await;
            let video = super::video_metadata(id.to_owned(), custom, metadata);
            assert_eq!(video.title, expected);
            assert_eq!(video.channel.as_deref(), Some("Example channel"));
            assert_eq!(
                video.thumbnail_url,
                "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg"
            );
        }
        server.abort();
    }

    #[test]
    fn offline_video_has_stable_title_and_thumbnail() {
        let video = super::video_metadata("dQw4w9WgXcQ".into(), "", None);
        assert_eq!(video.title, "YouTube video dQw4w9WgXcQ");
        assert_eq!(
            video.thumbnail_url,
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"
        );
        assert_eq!(video.channel, None);
    }

    #[test]
    fn accepts_individual_youtube_links() {
        for link in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=ignored",
            "https://youtu.be/dQw4w9WgXcQ?t=25",
            "https://youtube.com/shorts/dQw4w9WgXcQ",
            "https://youtube.com/live/dQw4w9WgXcQ",
        ] {
            assert_eq!(youtube_video_id(link).unwrap(), "dQw4w9WgXcQ");
        }
    }

    #[test]
    fn rejects_non_video_or_non_youtube_urls() {
        for link in [
            "http://localhost/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com.evil.example/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/playlist?list=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?v=a%3Cscript%3E",
            "https://evil.example@youtu.be/dQw4w9WgXcQ",
        ] {
            assert!(youtube_video_id(link).is_err());
        }
    }
}
