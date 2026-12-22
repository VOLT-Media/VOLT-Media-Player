use async_graphql::{Context, Object, Result};
use volt_model::identity::ids::{LibraryId, MediaSourceId};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::artifacts::subscription::{
    ArtifactEventFilter, artifact_event_from_envelope, validate_artifact_event_filter,
};
use crate::artifacts::types::{
    ArtifactEventHistoryInputType, ArtifactEventType, SeekArtifactCountsType, SeekArtifactType,
    SubtitleAssetType, TrickplayTileSetType,
};
use crate::context::{app_context, request_actor};

#[derive(Default)]
pub struct ArtifactsQuery;

#[Object]
impl ArtifactsQuery {
    async fn artifact_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<ArtifactEventHistoryInputType>,
    ) -> Result<Vec<ArtifactEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = artifact_history_parts(input)?;
        validate_artifact_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .artifact_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(events
            .into_iter()
            .filter_map(|event| artifact_event_from_envelope(&api.app, actor, &filter, event))
            .collect())
    }

    async fn seek_artifact_counts(
        &self,
        ctx: &Context<'_>,
        root_id: Option<String>,
    ) -> Result<SeekArtifactCountsType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let parsed_root_id = root_id
            .as_deref()
            .map(str::parse::<LibraryId>)
            .transpose()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let counts = api
            .app
            .seek_artifact_counts(actor, parsed_root_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(counts.into())
    }

    async fn subtitles(
        &self,
        ctx: &Context<'_>,
        item_id: String,
    ) -> Result<Vec<SubtitleAssetType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let item_id = item_id.trim();
        let artifacts = api
            .app
            .subtitle_artifacts(actor, item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artifacts
            .into_iter()
            .map(|artifact| SubtitleAssetType::from_summary(item_id, artifact))
            .collect())
    }

    async fn trickplay_tiles(
        &self,
        ctx: &Context<'_>,
        item_id: String,
        media_source_id: Option<String>,
        width: u32,
    ) -> Result<Option<TrickplayTileSetType>> {
        if width == 0 {
            return Err(async_graphql::Error::new(
                "trickplay width must be greater than zero",
            ));
        }
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let item_id = item_id.trim();
        let media_source_id = parse_optional_media_source_id(media_source_id.as_deref())?;
        let Some(record) = api
            .app
            .trickplay_artifact(actor, item_id, media_source_id, width)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        else {
            return Ok(None);
        };
        if record.thumbnail_count == 0 || record.tile_count == 0 {
            return Ok(None);
        }
        Ok(Some(TrickplayTileSetType::from_record(item_id, record)))
    }

    async fn seek_artifact(
        &self,
        ctx: &Context<'_>,
        item_id: String,
        media_source_id: Option<String>,
    ) -> Result<Option<SeekArtifactType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let item_id = item_id.trim();
        let media_source_id = parse_optional_media_source_id(media_source_id.as_deref())?;
        let Some(record) = api
            .app
            .seek_artifact(actor, item_id, media_source_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        else {
            return Ok(None);
        };
        Ok(Some(SeekArtifactType::from_record(item_id, record)))
    }
}

fn parse_optional_media_source_id(value: Option<&str>) -> Result<Option<MediaSourceId>> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.parse::<MediaSourceId>())
        .transpose()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn artifact_history_parts(
    input: Option<ArtifactEventHistoryInputType>,
) -> Result<(u64, u32, ArtifactEventFilter)> {
    let input = input.unwrap_or_default();
    let limit = input.limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
    if limit <= 0 {
        return Err(async_graphql::Error::new(
            "event history limit must be positive",
        ));
    }
    let limit = u32::try_from(limit)
        .map_err(|_| async_graphql::Error::new("event history limit is too large"))?;
    if limit > MAX_EVENT_HISTORY_LIMIT {
        return Err(async_graphql::Error::new(format!(
            "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
        )));
    }
    let filter = ArtifactEventFilter::from_input(input.filter)?;
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}
