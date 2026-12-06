use async_graphql::{Context, Object, Result};

use crate::artifacts::types::{
    DeleteSubtitleArtifactInputType, DeleteSubtitleArtifactPayloadType,
    SeekArtifactDeriveReportType, SubtitleArtifactDeriveReportType, SubtitleAssetType,
    TrickplayArtifactDeriveReportType,
};
use crate::context::{app_context, request_action, request_actor};

#[derive(Default)]
pub struct ArtifactsMutation;

#[Object]
impl ArtifactsMutation {
    async fn derive_pending_subtitle_artifacts(
        &self,
        ctx: &Context<'_>,
        limit: Option<u32>,
    ) -> Result<SubtitleArtifactDeriveReportType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let report = api
            .app
            .derive_pending_subtitle_artifacts_with_action(
                request_action(ctx),
                actor,
                limit.unwrap_or(64),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(report.into())
    }

    async fn derive_pending_seek_artifacts(
        &self,
        ctx: &Context<'_>,
        limit: Option<u32>,
    ) -> Result<SeekArtifactDeriveReportType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let report = api
            .app
            .derive_pending_seek_artifacts_with_action(
                request_action(ctx),
                actor,
                limit.unwrap_or(64),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(report.into())
    }

    async fn derive_pending_trickplay_artifacts(
        &self,
        ctx: &Context<'_>,
        limit: Option<u32>,
    ) -> Result<TrickplayArtifactDeriveReportType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let report = api
            .app
            .derive_pending_trickplay_artifacts_with_action(
                request_action(ctx),
                actor,
                limit.unwrap_or(64),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(report.into())
    }

    async fn delete_subtitle_artifact(
        &self,
        ctx: &Context<'_>,
        input: DeleteSubtitleArtifactInputType,
    ) -> Result<DeleteSubtitleArtifactPayloadType> {
        let item_id = input.item_id.trim();
        if item_id.is_empty() {
            return Err(async_graphql::Error::new("item id is required"));
        }

        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let deleted = api
            .app
            .delete_subtitle_artifact_with_action(
                request_action(ctx),
                actor,
                item_id,
                input.stream_index,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let subtitles = api
            .app
            .subtitle_artifacts(actor, item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .into_iter()
            .map(|artifact| SubtitleAssetType::from_summary(item_id, artifact))
            .collect();

        Ok(DeleteSubtitleArtifactPayloadType { deleted, subtitles })
    }
}
