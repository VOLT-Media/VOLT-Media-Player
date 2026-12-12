use async_graphql::{Context, Result, SimpleObject};
use volt_model::identity::ids::LibraryId;
use volt_server_core::app::ExternalVideo;

use crate::context::{app_context, request_actor};

#[derive(Debug, Clone, SimpleObject)]
pub struct ExternalVideoType {
    id: String,
    title: String,
    url: String,
    channel: Option<String>,
    thumbnail_url: String,
}

impl From<ExternalVideo> for ExternalVideoType {
    fn from(video: ExternalVideo) -> Self {
        let url = format!("https://www.youtube.com/watch?v={}", video.id);
        Self {
            id: video.id,
            title: video.title,
            url,
            channel: video.channel,
            thumbnail_url: video.thumbnail_url,
        }
    }
}

pub(super) fn root_id(value: &str) -> Result<LibraryId> {
    value
        .parse::<LibraryId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

pub(super) fn list(ctx: &Context<'_>, id: &str) -> Result<Vec<ExternalVideoType>> {
    app_context(ctx)
        .app
        .library_external_videos(request_actor(ctx), root_id(id)?)
        .map(|videos| videos.into_iter().map(Into::into).collect())
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
