//! Choosing between several files of one movie or episode.

use super::*;
use crate::library::service::media_features;
use crate::metadata::filename::edition;
use volt_model::library::{MediaSourceSummary, resolution_tier};
use volt_model::playback::model::PlayableVersion;

use super::decision::media_source_is_hdr;

/// Higher is better. The parts are compared in order.
type Rank = (u8, u8, bool, i64, bool);

/// The original picture beats a conversion. Among originals the sharpest wins, then
/// HDR (which only ranks as an original on a screen that shows it), then bitrate.
/// When every file needs converting, the result matters first and the work second.
fn rank(source: &SelectedPlaybackSource) -> Rank {
    let details = &source.technical_details;
    let hdr = media_source_is_hdr(details);
    match source.recommended_method {
        PlaybackMethod::DirectFile | PlaybackMethod::HlsRemux => (
            2,
            resolution_tier(details.width, details.height),
            hdr,
            bitrate(details),
            source.recommended_method == PlaybackMethod::DirectFile,
        ),
        PlaybackMethod::HlsTranscode => {
            let plan = source.transcode_plan_summary.as_ref();
            let target = |size: fn(&TranscodePlanSummary) -> Option<u32>, original| {
                plan.and_then(size).or(original)
            };
            let pixels =
                i64::from(details.width.unwrap_or(0)) * i64::from(details.height.unwrap_or(0));
            (
                1,
                resolution_tier(
                    target(|plan| plan.target_video_width, details.width),
                    target(|plan| plan.target_video_height, details.height),
                ),
                !hdr,
                -pixels,
                false,
            )
        }
        PlaybackMethod::Unsupported => (0, 0, false, 0, false),
    }
}

fn bitrate(details: &MediaSourceTechnicalDetails) -> i64 {
    i64::try_from(details.bitrate_bps.unwrap_or(0)).unwrap_or(i64::MAX)
}

/// The file to play: the remembered one while this device can play it, else the best.
/// Equal files keep the order they were added in.
fn pick(sources: &[SelectedPlaybackSource], choice: Option<MediaSourceId>) -> Option<usize> {
    let remembered = sources.iter().position(|source| {
        Some(source.source.id) == choice
            && source.recommended_method != PlaybackMethod::Unsupported
    });
    remembered.or_else(|| {
        (0..sources.len()).rev().max_by_key(|index| rank(&sources[*index]))
    })
}

impl<R> PlaybackService<R>
where
    R: LibraryRepository + Clone + 'static,
{
    pub(super) fn select_source(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        item: &ResolvedPlaybackItem,
        source_allowed: &dyn Fn(&MediaSourceRecord) -> bool,
        input: &PlaybackDecisionInput,
    ) -> Result<SelectedPlaybackSource> {
        let mut sources = self.playable_sources(
            actor,
            item,
            source_allowed,
            input.media_source_id,
            &input.playback_profile,
            input.selected_audio_track_index,
            input.selected_subtitle_track_index,
        )?;
        let choice = if sources.len() > 1 {
            self.version_choice(user_id, item)?
        } else {
            None
        };
        match pick(&sources, choice) {
            Some(index) => Ok(sources.swap_remove(index)),
            None if input.media_source_id.is_some() => {
                bail!("this version is no longer available")
            }
            None => bail!("no playable media source is available for this item"),
        }
    }

    fn version_choice(
        &self,
        user_id: UserId,
        item: &ResolvedPlaybackItem,
    ) -> Result<Option<MediaSourceId>> {
        self.store
            .version_choice(user_id, item.item_kind, &item.item_id)
    }

    /// The item's files, best picture first.
    pub(crate) fn playable_versions(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        item: &ResolvedPlaybackItem,
        source_allowed: &dyn Fn(&MediaSourceRecord) -> bool,
        playback_profile: &PlaybackProfile,
    ) -> Result<Vec<PlayableVersion>> {
        let mut sources = self.playable_sources(
            actor,
            item,
            source_allowed,
            None,
            playback_profile,
            None,
            None,
        )?;
        let choice = self.version_choice(user_id, item)?;
        let selected = pick(&sources, choice).map(|index| sources[index].source.id);
        sources.sort_by_key(|source| std::cmp::Reverse(picture(&source.technical_details)));
        Ok(sources
            .into_iter()
            .map(|SelectedPlaybackSource { source, technical_details: details, recommended_method, .. }| {
                PlayableVersion {
                    media_source_id: source.id,
                    edition: edition(&source.relative_path),
                    file_name: file_name(&source.relative_path).to_string(),
                    file_size_bytes: source.file_size_bytes,
                    width: details.width,
                    height: details.height,
                    duration_ms: details.duration_ms,
                    bitrate_bps: details.bitrate_bps,
                    media_features: media_features(&details),
                    video_codec: details.video_codec,
                    method: recommended_method,
                    is_chosen: Some(source.id) == choice,
                    is_selected: Some(source.id) == selected,
                }
            })
            .collect())
    }

    pub(crate) fn set_version_choice(
        &self,
        user_id: UserId,
        item: &ResolvedPlaybackItem,
        source_allowed: &dyn Fn(&MediaSourceRecord) -> bool,
        media_source_id: Option<MediaSourceId>,
    ) -> Result<()> {
        if let Some(id) = media_source_id
            && !item
                .media_sources
                .iter()
                .any(|source| source.id == id && source_allowed(source))
        {
            bail!("this version is no longer available");
        }
        self.store.set_version_choice(
            user_id,
            item.item_kind,
            &item.item_id,
            media_source_id,
            TimestampMs::now().0,
        )
    }

    /// The file that stands for an item where no device is known, such as its badges
    /// and chapters: the remembered version, else the one with the best picture.
    pub(crate) fn primary_source<'a>(
        &self,
        user_id: UserId,
        item_kind: PlaybackItemKind,
        item_id: &str,
        sources: &[&'a MediaSourceSummary],
    ) -> Result<Option<&'a MediaSourceSummary>> {
        if sources.len() < 2 {
            return Ok(sources.first().copied());
        }
        let choice = self.store.version_choice(user_id, item_kind, item_id)?;
        Ok(sources
            .iter()
            .find(|source| Some(source.id) == choice)
            .or_else(|| {
                sources
                    .iter()
                    .rev()
                    .max_by_key(|source| source.technical_details.as_ref().map(picture))
            })
            .copied())
    }
}

fn picture(details: &MediaSourceTechnicalDetails) -> (u8, bool, i64) {
    (
        resolution_tier(details.width, details.height),
        media_source_is_hdr(details),
        bitrate(details),
    )
}

fn file_name(relative_path: &str) -> &str {
    relative_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(relative_path)
}
