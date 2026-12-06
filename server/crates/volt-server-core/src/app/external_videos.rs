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
                "SELECT v.video_id, v.title FROM library_external_videos v
                 INNER JOIN library_roots r ON r.library_root_id = v.library_root_id
                 WHERE v.library_root_id = {} AND r.collection_type = 'other' AND r.enabled
                 ORDER BY LOWER(v.title), v.video_id",
                &[SqlArg::Text(root_id.to_string())],
            )
            .await?;
            rows.iter()
                .map(|row| {
                    Ok(ExternalVideo {
                        id: row.text("video_id")?,
                        title: row.text("title")?,
                    })
                })
                .collect()
        })
    }

    pub fn add_library_youtube_video(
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
        if title.is_empty() || title.chars().count() > 160 || title.chars().any(char::is_control) {
            bail!("Enter a video title of at most 160 characters.");
        }
        let video = ExternalVideo {
            id: youtube_video_id(url)?,
            title: title.to_owned(),
        };
        let store = self.datastore.datastore();
        let result = video.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&store, "add_library_youtube_video", move |tx| {
                let args = [
                    SqlArg::Text(video.id.clone()), SqlArg::Text(video.title.clone()),
                    SqlArg::Text(root_id.to_string()), SqlArg::Text(root_id.to_string()),
                ];
                Box::pin(async move {
                    let inserted = SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO library_external_videos (library_root_id, video_id, title)
                         SELECT library_root_id, {}, {} FROM library_roots
                         WHERE library_root_id = {} AND collection_type = 'other' AND enabled
                         AND (SELECT COUNT(*) FROM library_external_videos WHERE library_root_id = {}) < 500
                         ON CONFLICT (library_root_id, video_id) DO NOTHING",
                        &args,
                    ).await?;
                    if inserted != 1 {
                        bail!("The video is already added, this is not an enabled Other library, or the library has reached its {MAX_VIDEOS}-video limit.");
                    }
                    Ok(())
                })
            }).await
        })?;
        Ok(result)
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
                         AND EXISTS (SELECT 1 FROM library_roots WHERE library_root_id = {} AND collection_type = 'other')",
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
