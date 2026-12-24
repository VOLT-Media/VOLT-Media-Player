use volt_model::media_runtime::MediaHardwareAcceleration;

use crate::media_runtime::stream::{HlsOutputVideoCodec, HlsSourceVideo};

const SOFTWARE_TONE_MAP_FILTER: &str =
    "tonemapx=tonemap=bt2390:desat=0:peak=100:t=bt709:m=bt709:p=bt709:format=yuv420p:range=full";
const ZSCALE_TONE_MAP_FILTER: &str = concat!(
    "zscale=t=linear:npl=100,format=gbrpf32le,",
    "zscale=p=bt709,tonemap=tonemap=hable:desat=0:peak=100,",
    "zscale=t=bt709:m=bt709:out_range=full,format=yuv420p",
);

/// FFmpeg builds without `tonemap_cuda` can still convert HDR on an NVIDIA card with
/// libplacebo, which runs on Vulkan and also reads Dolby Vision metadata.
const LIBPLACEBO_TONE_MAP_OPTIONS: &str = concat!(
    "format=yuv420p:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:",
    "tonemapping=bt.2390",
);

pub(crate) struct HlsVideoFilterContext<'a> {
    pub(crate) source_video: Option<&'a HlsSourceVideo>,
    pub(crate) output_video_codec: HlsOutputVideoCodec,
    pub(crate) tone_map_hdr_to_sdr: bool,
    pub(crate) can_tonemap_hdr_to_sdr: bool,
    pub(crate) can_hardware_tonemap_hdr_to_sdr: bool,
    pub(crate) can_software_tonemap_hdr_to_sdr: bool,
    /// Convert HDR with libplacebo on the NVIDIA card. Set only for a validated stack.
    pub(crate) libplacebo_tone_map: bool,
    pub(crate) target_width: Option<u32>,
    pub(crate) target_height: Option<u32>,
    pub(crate) active_hardware_acceleration: Option<MediaHardwareAcceleration>,
    pub(crate) hardware_decode_acceleration: Option<MediaHardwareAcceleration>,
    pub(crate) supported_hardware_filters: &'a [String],
    pub(crate) supported_software_filters: &'a [String],
}

struct VideoNormalizationFilters {
    filters: Vec<String>,
    outputs_hardware_frames: bool,
}

struct NormalizationStep {
    filters: Vec<String>,
    outputs_hardware_frames: bool,
}

pub(crate) fn hls_video_filter_chain(context: &HlsVideoFilterContext<'_>) -> Vec<String> {
    if context.libplacebo_tone_map {
        return libplacebo_filter_chain(context);
    }
    let normalization = video_normalization_filters(context);
    let mut filters = normalization.filters;
    if let Some(filter) = tone_map_filter(context, normalization.outputs_hardware_frames) {
        filters.push(filter.to_string());
    } else if !normalization.outputs_hardware_frames {
        if let Some(filter) = software_output_format_filter(context) {
            filters.push(filter.to_string());
        }
        if let Some(filter) = hardware_upload_filter(context) {
            filters.push(filter.to_string());
        }
    }
    filters
}

/// Frames cross from the NVIDIA decoder to Vulkan through system memory. Handing them over
/// inside the card is faster, but FFmpeg 9.0 hangs that way when the picture stays 4K.
fn libplacebo_filter_chain(context: &HlsVideoFilterContext<'_>) -> Vec<String> {
    let mut filters = Vec::new();
    let mut size = target_scale_dimensions(context);
    if hardware_decode_active_for(context, MediaHardwareAcceleration::Nvenc) {
        // Shrink the picture before the copy, so there is less to copy.
        filters.push(match size.take() {
            Some((width, height)) => format!("scale_cuda=w={width}:h={height}:format=p010"),
            None => "scale_cuda=format=p010".to_string(),
        });
        filters.push("hwdownload".to_string());
        filters.push("format=p010".to_string());
    }
    if let Some(source_video) = context.source_video {
        if source_video.is_interlaced == Some(true) {
            filters.push("bwdif=0:-1:0".to_string());
        }
        filters.extend(rotation_filters(source_video.rotation_degrees));
    }
    filters.push(match size {
        Some((width, height)) => {
            format!("libplacebo=w={width}:h={height}:{LIBPLACEBO_TONE_MAP_OPTIONS}")
        }
        None => format!("libplacebo={LIBPLACEBO_TONE_MAP_OPTIONS}"),
    });
    if context
        .source_video
        .is_some_and(|source_video| source_video.is_anamorphic == Some(true))
    {
        filters.push("setsar=1".to_string());
    }
    filters
}

pub(crate) fn hls_source_video_requires_noautorotate(
    source_video: Option<&HlsSourceVideo>,
) -> bool {
    source_video
        .and_then(|source_video| source_video.rotation_degrees)
        .is_some_and(|rotation| normalize_rotation_degrees(rotation) != 0)
}

fn video_normalization_filters(context: &HlsVideoFilterContext<'_>) -> VideoNormalizationFilters {
    let Some(source_video) = context.source_video else {
        return VideoNormalizationFilters {
            filters: Vec::new(),
            outputs_hardware_frames: false,
        };
    };
    let mut filters = Vec::new();
    let mut outputs_hardware_frames = false;
    if source_video.is_interlaced == Some(true) {
        let deinterlace_step = deinterlace_filter(context);
        outputs_hardware_frames = deinterlace_step.outputs_hardware_frames;
        filters.extend(deinterlace_step.filters);
    }
    if let Some(rotation_step) = rotation_filter(context, outputs_hardware_frames) {
        outputs_hardware_frames = rotation_step.outputs_hardware_frames;
        filters.extend(rotation_step.filters);
    }
    if let Some(scale_step) = scale_filter(context, outputs_hardware_frames) {
        outputs_hardware_frames = scale_step.outputs_hardware_frames;
        filters.extend(scale_step.filters);
    }
    if source_video.is_anamorphic == Some(true) {
        filters.push("setsar=1".to_string());
    }
    VideoNormalizationFilters {
        filters,
        outputs_hardware_frames,
    }
}

fn deinterlace_filter(context: &HlsVideoFilterContext<'_>) -> NormalizationStep {
    hardware_deinterlace_filter(context).unwrap_or_else(|| NormalizationStep {
        filters: vec!["bwdif=0:-1:0".to_string()],
        outputs_hardware_frames: false,
    })
}

fn hardware_deinterlace_filter(context: &HlsVideoFilterContext<'_>) -> Option<NormalizationStep> {
    let source_video = context.source_video?;
    if source_video_requires_software_post_deinterlace_filters(context, source_video) {
        return None;
    }
    let acceleration = context.active_hardware_acceleration?;
    let filter = hardware_deinterlace_filter_value(context, acceleration)?;
    if hardware_decode_active_for(context, acceleration) {
        return Some(NormalizationStep {
            filters: vec![filter.to_string()],
            outputs_hardware_frames: true,
        });
    }
    if should_tone_map(context) && hardware_tone_map_filter(context, true).is_none() {
        return None;
    }
    let upload_filter = hardware_deinterlace_upload_filter(
        context,
        acceleration,
        should_tone_map(context) && hardware_tone_map_filter(context, true).is_some(),
    )?;
    Some(NormalizationStep {
        filters: vec![format!("{upload_filter},{filter}")],
        outputs_hardware_frames: true,
    })
}

fn hardware_deinterlace_filter_value(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
) -> Option<&'static str> {
    match acceleration {
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "deinterlace_vaapi") =>
        {
            Some("deinterlace_vaapi=rate=frame")
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "deinterlace_qsv") => {
            Some("deinterlace_qsv=mode=2")
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "bwdif_cuda") => {
            Some("bwdif_cuda=0:-1:0")
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "yadif_cuda") => {
            Some("yadif_cuda=0:-1:0")
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "bwdif_videotoolbox") =>
        {
            Some("bwdif_videotoolbox=0:-1:0")
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "yadif_videotoolbox") =>
        {
            Some("yadif_videotoolbox=0:-1:0")
        }
        _ => None,
    }
}

fn hardware_deinterlace_upload_filter(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
    preserve_ten_bit: bool,
) -> Option<&'static str> {
    match acceleration {
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "deinterlace_vaapi") && preserve_ten_bit =>
        {
            Some("format=p010,hwupload")
        }
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "deinterlace_vaapi") =>
        {
            Some("format=nv12,hwupload")
        }
        MediaHardwareAcceleration::Qsv
            if supports_hardware_filter(context, "deinterlace_qsv") && preserve_ten_bit =>
        {
            Some("format=p010,hwupload=extra_hw_frames=64,format=qsv")
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "deinterlace_qsv") => {
            Some("format=nv12,hwupload=extra_hw_frames=64,format=qsv")
        }
        MediaHardwareAcceleration::Nvenc
            if preserve_ten_bit && supports_hardware_filter(context, "hwupload_cuda") =>
        {
            Some("format=p010,hwupload_cuda")
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "hwupload_cuda") => {
            Some("format=nv12,hwupload_cuda")
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "bwdif_videotoolbox")
                || supports_hardware_filter(context, "yadif_videotoolbox") =>
        {
            None
        }
        _ => None,
    }
}

fn source_video_requires_software_post_deinterlace_filters(
    context: &HlsVideoFilterContext<'_>,
    source_video: &HlsSourceVideo,
) -> bool {
    source_video.is_anamorphic == Some(true)
        || source_video
            .rotation_degrees
            .map(normalize_rotation_degrees)
            .is_some_and(|rotation| {
                rotation != 0 && hardware_rotation_filter(context, rotation, true).is_none()
            })
        || (target_scale_dimensions(context).is_some()
            && hardware_scale_filter(context, true).is_none())
}

fn rotation_filter(
    context: &HlsVideoFilterContext<'_>,
    input_hardware_frames: bool,
) -> Option<NormalizationStep> {
    let rotation = context
        .source_video
        .and_then(|source_video| source_video.rotation_degrees)
        .map(normalize_rotation_degrees)?;
    if rotation == 0 {
        return None;
    }
    hardware_rotation_filter(context, rotation, input_hardware_frames).or_else(|| {
        Some(NormalizationStep {
            filters: rotation_filters(Some(rotation)),
            outputs_hardware_frames: false,
        })
    })
}

fn hardware_rotation_filter(
    context: &HlsVideoFilterContext<'_>,
    rotation: i32,
    input_hardware_frames: bool,
) -> Option<NormalizationStep> {
    let acceleration = context.active_hardware_acceleration?;
    if should_tone_map(context) && hardware_tone_map_filter(context, true).is_none() {
        return None;
    }
    let preserve_ten_bit =
        should_tone_map(context) && hardware_tone_map_filter(context, true).is_some();
    let filter = hardware_rotation_filter_value(context, acceleration, rotation, preserve_ten_bit)?;
    let input_hardware_frames =
        input_hardware_frames || hardware_decode_active_for(context, acceleration);
    if input_hardware_frames {
        return Some(NormalizationStep {
            filters: vec![filter],
            outputs_hardware_frames: true,
        });
    }
    let upload_filter = hardware_rotation_upload_filter(context, acceleration, preserve_ten_bit)?;
    Some(NormalizationStep {
        filters: vec![format!("{upload_filter},{filter}")],
        outputs_hardware_frames: true,
    })
}

fn hardware_rotation_filter_value(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
    rotation: i32,
    preserve_ten_bit: bool,
) -> Option<String> {
    let direction = hardware_rotation_direction(rotation)?;
    match acceleration {
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "transpose_vaapi") =>
        {
            Some(format!("transpose_vaapi=dir={direction}"))
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "vpp_qsv") => {
            let format = if preserve_ten_bit { "p010" } else { "nv12" };
            Some(format!("vpp_qsv=format={format}:transpose={direction}"))
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "transpose_cuda") => {
            Some(format!("transpose_cuda=dir={direction}"))
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "transpose_vt") =>
        {
            Some(format!("transpose_vt=dir={direction}"))
        }
        _ => None,
    }
}

fn hardware_rotation_upload_filter(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
    preserve_ten_bit: bool,
) -> Option<&'static str> {
    match acceleration {
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "transpose_vaapi") && preserve_ten_bit =>
        {
            Some("format=p010,hwupload")
        }
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "transpose_vaapi") =>
        {
            Some("format=nv12,hwupload")
        }
        MediaHardwareAcceleration::Qsv
            if supports_hardware_filter(context, "vpp_qsv") && preserve_ten_bit =>
        {
            Some("format=p010,hwupload=extra_hw_frames=64,format=qsv")
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "vpp_qsv") => {
            Some("format=nv12,hwupload=extra_hw_frames=64,format=qsv")
        }
        MediaHardwareAcceleration::Nvenc
            if preserve_ten_bit && supports_hardware_filter(context, "hwupload_cuda") =>
        {
            Some("format=p010,hwupload_cuda")
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "hwupload_cuda") => {
            Some("format=nv12,hwupload_cuda")
        }
        _ => None,
    }
}

fn hardware_rotation_direction(rotation: i32) -> Option<&'static str> {
    match rotation {
        90 => Some("cclock"),
        180 => Some("reversal"),
        270 => Some("clock"),
        _ => None,
    }
}

fn scale_filter(
    context: &HlsVideoFilterContext<'_>,
    input_hardware_frames: bool,
) -> Option<NormalizationStep> {
    let (width, height) = target_scale_dimensions(context)?;
    hardware_scale_filter(context, input_hardware_frames).or_else(|| {
        if input_hardware_frames {
            Some(NormalizationStep {
                filters: vec![format!("hwdownload,format=nv12,scale={width}:{height}")],
                outputs_hardware_frames: false,
            })
        } else {
            Some(NormalizationStep {
                filters: vec![format!("scale={width}:{height}")],
                outputs_hardware_frames: false,
            })
        }
    })
}

fn hardware_scale_filter(
    context: &HlsVideoFilterContext<'_>,
    input_hardware_frames: bool,
) -> Option<NormalizationStep> {
    let (width, height) = target_scale_dimensions(context)?;
    let acceleration = context.active_hardware_acceleration?;
    if should_tone_map(context) && hardware_tone_map_filter(context, true).is_none() {
        return None;
    }
    let preserve_ten_bit =
        should_tone_map(context) && hardware_tone_map_filter(context, true).is_some();
    let filter =
        hardware_scale_filter_value(context, acceleration, width, height, preserve_ten_bit)?;
    let input_hardware_frames =
        input_hardware_frames || hardware_decode_active_for(context, acceleration);
    if input_hardware_frames {
        return Some(NormalizationStep {
            filters: vec![filter],
            outputs_hardware_frames: true,
        });
    }
    let upload_filter = hardware_scale_upload_filter(context, acceleration, preserve_ten_bit)?;
    Some(NormalizationStep {
        filters: vec![format!("{upload_filter},{filter}")],
        outputs_hardware_frames: true,
    })
}

fn hardware_scale_filter_value(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
    width: u32,
    height: u32,
    preserve_ten_bit: bool,
) -> Option<String> {
    let hardware_format = if preserve_ten_bit { "p010" } else { "nv12" };
    match acceleration {
        MediaHardwareAcceleration::Vaapi if supports_hardware_filter(context, "scale_vaapi") => {
            Some(format!(
                "scale_vaapi=w={width}:h={height}:format={hardware_format}"
            ))
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "vpp_qsv") => Some(
            format!("vpp_qsv=w={width}:h={height}:format={hardware_format}"),
        ),
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "scale_cuda") => {
            let cuda_format = if preserve_ten_bit { "p010" } else { "yuv420p" };
            Some(format!(
                "scale_cuda=w={width}:h={height}:format={cuda_format}"
            ))
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "scale_vt") =>
        {
            Some(format!("scale_vt=w={width}:h={height}"))
        }
        MediaHardwareAcceleration::Rkmpp if supports_hardware_filter(context, "vpp_rkrga") => Some(
            format!("vpp_rkrga=w={width}:h={height}:format={hardware_format}"),
        ),
        _ => None,
    }
}

fn hardware_scale_upload_filter(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
    preserve_ten_bit: bool,
) -> Option<&'static str> {
    match acceleration {
        MediaHardwareAcceleration::Vaapi
            if supports_hardware_filter(context, "scale_vaapi") && preserve_ten_bit =>
        {
            Some("format=p010,hwupload")
        }
        MediaHardwareAcceleration::Vaapi if supports_hardware_filter(context, "scale_vaapi") => {
            Some("format=nv12,hwupload")
        }
        MediaHardwareAcceleration::Qsv
            if supports_hardware_filter(context, "vpp_qsv") && preserve_ten_bit =>
        {
            Some("format=p010,hwupload=extra_hw_frames=64,format=qsv")
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "vpp_qsv") => {
            Some("format=nv12,hwupload=extra_hw_frames=64,format=qsv")
        }
        MediaHardwareAcceleration::Nvenc
            if preserve_ten_bit && supports_hardware_filter(context, "hwupload_cuda") =>
        {
            Some("format=p010,hwupload_cuda")
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "hwupload_cuda") => {
            Some("format=nv12,hwupload_cuda")
        }
        _ => None,
    }
}

fn target_scale_dimensions(context: &HlsVideoFilterContext<'_>) -> Option<(u32, u32)> {
    let width = context.target_width.filter(|width| *width > 0)?;
    let height = context.target_height.filter(|height| *height > 0)?;
    if matches!(
        (
            context.active_hardware_acceleration,
            context.output_video_codec
        ),
        (
            Some(MediaHardwareAcceleration::V4l2m2m),
            HlsOutputVideoCodec::H264
        )
    ) {
        return Some((((width / 64).max(1)) * 64, ((height / 2).max(1)) * 2));
    }
    Some((width, height))
}

fn rotation_filters(rotation_degrees: Option<i32>) -> Vec<String> {
    match rotation_degrees.map(normalize_rotation_degrees) {
        Some(90) => vec!["transpose=cclock".to_string()],
        Some(180) => vec!["hflip".to_string(), "vflip".to_string()],
        Some(270) => vec!["transpose=clock".to_string()],
        _ => Vec::new(),
    }
}

fn normalize_rotation_degrees(rotation: i32) -> i32 {
    rotation.rem_euclid(360)
}

fn tone_map_filter(
    context: &HlsVideoFilterContext<'_>,
    input_hardware_frames: bool,
) -> Option<&'static str> {
    if !should_tone_map(context) {
        return None;
    }
    hardware_tone_map_filter(context, input_hardware_frames)
        .or_else(|| software_tone_map_filter(context))
}

fn should_tone_map(context: &HlsVideoFilterContext<'_>) -> bool {
    context.tone_map_hdr_to_sdr
        && (context.can_hardware_tonemap_hdr_to_sdr || context.can_software_tonemap_hdr_to_sdr)
        && context.can_tonemap_hdr_to_sdr
        && context.source_video.is_some_and(hls_source_video_is_hdr)
}

fn software_tone_map_filter(context: &HlsVideoFilterContext<'_>) -> Option<&'static str> {
    if !context.can_software_tonemap_hdr_to_sdr {
        return None;
    }
    if supports_software_filter(context, "tonemapx") {
        return Some(SOFTWARE_TONE_MAP_FILTER);
    }
    if supports_software_filter(context, "zscale")
        && supports_software_filter(context, "tonemap")
        && !context
            .source_video
            .is_some_and(hls_source_video_is_dolby_vision)
    {
        return Some(ZSCALE_TONE_MAP_FILTER);
    }
    None
}

fn hardware_tone_map_filter(
    context: &HlsVideoFilterContext<'_>,
    input_hardware_frames: bool,
) -> Option<&'static str> {
    if !context.can_hardware_tonemap_hdr_to_sdr {
        return None;
    }
    let acceleration = context.active_hardware_acceleration?;
    let input_hardware_frames =
        input_hardware_frames || hardware_decode_active_for(context, acceleration);
    match acceleration {
        MediaHardwareAcceleration::Vaapi if supports_hardware_filter(context, "tonemap_vaapi") => {
            if input_hardware_frames {
                Some("tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709:extra_hw_frames=32")
            } else {
                Some(
                    "format=p010,hwupload,tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709:extra_hw_frames=32",
                )
            }
        }
        MediaHardwareAcceleration::Qsv if supports_hardware_filter(context, "vpp_qsv") => {
            if input_hardware_frames {
                Some("vpp_qsv=tonemap=1:format=nv12:async_depth=2")
            } else {
                Some(
                    "format=p010,hwupload=extra_hw_frames=64,format=qsv,vpp_qsv=tonemap=1:format=nv12:async_depth=2",
                )
            }
        }
        MediaHardwareAcceleration::Nvenc if supports_hardware_filter(context, "tonemap_cuda") => {
            if input_hardware_frames {
                Some(
                    "tonemap_cuda=format=yuv420p:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0",
                )
            } else if supports_hardware_filter(context, "hwupload_cuda") {
                Some(
                    "format=p010,hwupload_cuda,tonemap_cuda=format=yuv420p:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0",
                )
            } else {
                None
            }
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "scale_vt") =>
        {
            Some("scale_vt=color_matrix=bt709:color_primaries=bt709:color_transfer=bt709")
        }
        MediaHardwareAcceleration::VideoToolbox
            if supports_hardware_filter(context, "tonemap_videotoolbox") =>
        {
            Some(
                "tonemap_videotoolbox=format=nv12:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0",
            )
        }
        MediaHardwareAcceleration::Rkmpp
            if input_hardware_frames && supports_hardware_filter(context, "tonemap_opencl") =>
        {
            Some(
                "hwmap=derive_device=opencl,tonemap_opencl=format=nv12:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0,hwmap=derive_device=rkmpp:reverse=1,format=drm_prime",
            )
        }
        _ => None,
    }
}

fn hardware_upload_filter(context: &HlsVideoFilterContext<'_>) -> Option<&'static str> {
    let _ = context.output_video_codec;
    let acceleration = context.active_hardware_acceleration?;
    if hardware_decode_active_for(context, acceleration) {
        return None;
    }
    match acceleration {
        MediaHardwareAcceleration::Vaapi => Some("format=nv12,hwupload"),
        MediaHardwareAcceleration::Qsv => {
            Some("format=nv12,hwupload=extra_hw_frames=64,format=qsv")
        }
        _ => None,
    }
}

fn software_output_format_filter(context: &HlsVideoFilterContext<'_>) -> Option<&'static str> {
    let needs_software_format = match context.active_hardware_acceleration {
        Some(MediaHardwareAcceleration::V4l2m2m) => true,
        Some(MediaHardwareAcceleration::Nvenc) => {
            !hardware_decode_active_for(context, MediaHardwareAcceleration::Nvenc)
                && !context.tone_map_hdr_to_sdr
        }
        _ => false,
    };
    // NVENC H.264 High requires 8-bit input, including when a software decoder
    // returns 10-bit AV1/HEVC frames. Preserve CUDA surfaces and tone-map paths.
    (needs_software_format && context.output_video_codec == HlsOutputVideoCodec::H264)
        .then_some("format=yuv420p")
}

fn hardware_decode_active_for(
    context: &HlsVideoFilterContext<'_>,
    acceleration: MediaHardwareAcceleration,
) -> bool {
    context
        .hardware_decode_acceleration
        .is_some_and(|decode_acceleration| decode_acceleration == acceleration)
}

fn supports_hardware_filter(context: &HlsVideoFilterContext<'_>, filter: &str) -> bool {
    context
        .supported_hardware_filters
        .iter()
        .any(|value| value == filter)
}

fn supports_software_filter(context: &HlsVideoFilterContext<'_>, filter: &str) -> bool {
    context
        .supported_software_filters
        .iter()
        .any(|value| value == filter)
}

pub(crate) fn hls_source_video_is_hdr(source_video: &HlsSourceVideo) -> bool {
    if source_video
        .bit_depth
        .is_some_and(|bit_depth| bit_depth < 10)
    {
        return false;
    }
    source_video
        .color_range
        .as_deref()
        .is_some_and(|range| range.eq_ignore_ascii_case("hdr"))
        || source_video
            .color_range_type
            .as_deref()
            .is_some_and(|range_type| {
                !matches!(
                    range_type.trim().to_ascii_lowercase().as_str(),
                    "sdr" | "unknown"
                )
            })
        || source_video
            .color_transfer
            .as_deref()
            .is_some_and(|transfer| {
                matches!(
                    transfer.trim().to_ascii_lowercase().as_str(),
                    "smpte2084" | "arib-std-b67"
                )
            })
}

fn hls_source_video_is_dolby_vision(source_video: &HlsSourceVideo) -> bool {
    source_video
        .color_range_type
        .as_deref()
        .is_some_and(|range_type| {
            matches!(
                range_type.trim().to_ascii_lowercase().as_str(),
                "dovi" | "dolby_vision" | "dolby vision"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_video() -> HlsSourceVideo {
        HlsSourceVideo {
            dovi_profile: None,
            codec: Some("h264".to_string()),
            profile: None,
            bit_depth: Some(8),
            color_range: Some("sdr".to_string()),
            color_range_type: Some("sdr".to_string()),
            color_transfer: Some("bt709".to_string()),
            frame_rate_millihz: Some(24_000),
            is_interlaced: Some(false),
            rotation_degrees: None,
            is_anamorphic: Some(false),
        }
    }

    fn context(source_video: Option<&HlsSourceVideo>) -> HlsVideoFilterContext<'_> {
        HlsVideoFilterContext {
            source_video,
            output_video_codec: HlsOutputVideoCodec::H264,
            tone_map_hdr_to_sdr: false,
            can_tonemap_hdr_to_sdr: false,
            can_hardware_tonemap_hdr_to_sdr: false,
            can_software_tonemap_hdr_to_sdr: false,
            libplacebo_tone_map: false,
            target_width: None,
            target_height: None,
            active_hardware_acceleration: None,
            hardware_decode_acceleration: None,
            supported_hardware_filters: &[],
            supported_software_filters: &[],
        }
    }

    #[test]
    fn filter_chain_deinterlaces_interlaced_sources() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);

        assert_eq!(
            hls_video_filter_chain(&context(Some(&source_video))),
            vec!["bwdif=0:-1:0".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_vaapi_deinterlace_when_hardware_decode_is_active() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters = vec!["deinterlace_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["deinterlace_vaapi=rate=frame".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_qsv_deinterlace_when_hardware_decode_is_active() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Qsv);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Qsv);
        let supported_hardware_filters = vec!["deinterlace_qsv".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["deinterlace_qsv=mode=2".to_string()]
        );
    }

    #[test]
    fn filter_chain_prefers_cuda_bwdif_deinterlace_when_available() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        let supported_hardware_filters = vec!["yadif_cuda".to_string(), "bwdif_cuda".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["bwdif_cuda=0:-1:0".to_string()]
        );
    }

    #[test]
    fn filter_chain_falls_back_to_software_deinterlace_when_hardware_filter_is_missing() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Vaapi);

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["bwdif=0:-1:0".to_string()]
        );
    }

    #[test]
    fn filter_chain_keeps_software_deinterlace_when_rotation_requires_software_filter() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        source_video.rotation_degrees = Some(90);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters = vec!["deinterlace_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["bwdif=0:-1:0".to_string(), "transpose=cclock".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_hardware_deinterlace_and_transpose_when_both_are_available() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        source_video.rotation_degrees = Some(90);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters = vec![
            "deinterlace_vaapi".to_string(),
            "transpose_vaapi".to_string(),
        ];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "deinterlace_vaapi=rate=frame".to_string(),
                "transpose_vaapi=dir=cclock".to_string(),
            ]
        );
    }

    #[test]
    fn filter_chain_skips_upload_when_hardware_decode_matches_active_acceleration() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Vaapi);

        assert!(hls_video_filter_chain(&context).is_empty());
    }

    #[test]
    fn filter_chain_uploads_when_hardware_encoding_uses_software_decode() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["format=nv12,hwupload".to_string()]
        );
    }

    #[test]
    fn filter_chain_scales_in_software_when_no_hardware_scaler_is_active() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.target_width = Some(1280);
        context.target_height = Some(720);

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["scale=1280:720".to_string()]
        );
    }

    #[test]
    fn filter_chain_rounds_h264_v4l2m2m_scale_width_to_macroblock_boundary() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::V4l2m2m);
        context.output_video_codec = HlsOutputVideoCodec::H264;
        context.target_width = Some(1919);
        context.target_height = Some(1079);

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["scale=1856:1078".to_string(), "format=yuv420p".to_string()]
        );
    }

    #[test]
    fn filter_chain_formats_h264_v4l2m2m_input_as_yuv420p() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::V4l2m2m);
        context.output_video_codec = HlsOutputVideoCodec::H264;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["format=yuv420p".to_string()]
        );
    }

    #[test]
    fn nvenc_h264_converts_ten_bit_sdr_frames_without_changing_hevc() {
        let mut source = source_video();
        source.bit_depth = Some(10);
        let mut context = context(Some(&source));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        context.output_video_codec = HlsOutputVideoCodec::H264;
        assert_eq!(hls_video_filter_chain(&context), vec!["format=yuv420p"]);
        context.output_video_codec = HlsOutputVideoCodec::Hevc;
        assert!(hls_video_filter_chain(&context).is_empty());
        context.output_video_codec = HlsOutputVideoCodec::H264;
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        assert!(hls_video_filter_chain(&context).is_empty());
    }

    #[test]
    fn filter_chain_uploads_into_vaapi_scale_when_software_decode_feeds_hardware_encode() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.target_width = Some(1280);
        context.target_height = Some(720);
        let supported_hardware_filters = vec!["scale_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["format=nv12,hwupload,scale_vaapi=w=1280:h=720:format=nv12".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_qsv_scale_when_hardware_decode_is_active() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Qsv);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Qsv);
        context.target_width = Some(1280);
        context.target_height = Some(720);
        let supported_hardware_filters = vec!["vpp_qsv".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["vpp_qsv=w=1280:h=720:format=nv12".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_rkrga_scale_when_rkmpp_decode_is_active() {
        let source_video = source_video();
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Rkmpp);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Rkmpp);
        context.target_width = Some(1280);
        context.target_height = Some(720);
        let supported_hardware_filters = vec!["vpp_rkrga".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["vpp_rkrga=w=1280:h=720:format=nv12".to_string()]
        );
    }

    #[test]
    fn filter_chain_reuses_uploaded_scale_frames_for_hardware_tonemap() {
        let mut source_video = source_video();
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_hardware_tonemap_hdr_to_sdr = true;
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        context.target_width = Some(1280);
        context.target_height = Some(720);
        let supported_hardware_filters =
            vec!["scale_vaapi".to_string(), "tonemap_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "format=p010,hwupload,scale_vaapi=w=1280:h=720:format=p010".to_string(),
                "tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709:extra_hw_frames=32".to_string(),
            ]
        );
    }

    #[test]
    fn filter_chain_maps_rkmpp_frames_through_opencl_tonemap() {
        let mut source_video = source_video();
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_hardware_tonemap_hdr_to_sdr = true;
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Rkmpp);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Rkmpp);
        let supported_hardware_filters = vec!["tonemap_opencl".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "hwmap=derive_device=opencl,tonemap_opencl=format=nv12:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0,hwmap=derive_device=rkmpp:reverse=1,format=drm_prime".to_string(),
            ]
        );
    }

    #[test]
    fn filter_chain_uploads_into_vaapi_transpose_when_software_decode_feeds_hardware_encode() {
        let mut source_video = source_video();
        source_video.rotation_degrees = Some(270);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters = vec!["transpose_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["format=nv12,hwupload,transpose_vaapi=dir=clock".to_string()]
        );
    }

    #[test]
    fn filter_chain_uploads_into_qsv_transpose_when_software_decode_feeds_hardware_encode() {
        let mut source_video = source_video();
        source_video.rotation_degrees = Some(180);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Qsv);
        let supported_hardware_filters = vec!["vpp_qsv".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "format=nv12,hwupload=extra_hw_frames=64,format=qsv,vpp_qsv=format=nv12:transpose=reversal"
                    .to_string()
            ]
        );
    }

    #[test]
    fn filter_chain_uses_cuda_transpose_when_hardware_decode_is_active() {
        let mut source_video = source_video();
        source_video.rotation_degrees = Some(270);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        context.hardware_decode_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        let supported_hardware_filters = vec!["transpose_cuda".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["transpose_cuda=dir=clock".to_string()]
        );
    }

    #[test]
    fn filter_chain_reuses_uploaded_transpose_frames_for_hardware_tonemap() {
        let mut source_video = source_video();
        source_video.rotation_degrees = Some(90);
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_hardware_tonemap_hdr_to_sdr = true;
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters =
            vec!["transpose_vaapi".to_string(), "tonemap_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "format=p010,hwupload,transpose_vaapi=dir=cclock".to_string(),
                "tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709:extra_hw_frames=32".to_string(),
            ]
        );
    }

    #[test]
    fn filter_chain_uploads_into_vaapi_deinterlace_when_software_decode_feeds_hardware_encode() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters = vec!["deinterlace_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["format=nv12,hwupload,deinterlace_vaapi=rate=frame".to_string()]
        );
    }

    #[test]
    fn filter_chain_uploads_into_qsv_deinterlace_when_software_decode_feeds_hardware_encode() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Qsv);
        let supported_hardware_filters = vec!["deinterlace_qsv".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "format=nv12,hwupload=extra_hw_frames=64,format=qsv,deinterlace_qsv=mode=2"
                    .to_string()
            ]
        );
    }

    #[test]
    fn filter_chain_uploads_into_cuda_deinterlace_when_software_decode_feeds_hardware_encode() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        let supported_hardware_filters =
            vec!["bwdif_cuda".to_string(), "hwupload_cuda".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["format=nv12,hwupload_cuda,bwdif_cuda=0:-1:0".to_string()]
        );
    }

    #[test]
    fn filter_chain_falls_back_when_cuda_deinterlace_upload_is_missing() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        let mut context = context(Some(&source_video));
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        let supported_hardware_filters = vec!["bwdif_cuda".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec!["bwdif=0:-1:0".to_string(), "format=yuv420p".to_string()]
        );
    }

    #[test]
    fn filter_chain_reuses_uploaded_deinterlace_frames_for_hardware_tonemap() {
        let mut source_video = source_video();
        source_video.is_interlaced = Some(true);
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_hardware_tonemap_hdr_to_sdr = true;
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Vaapi);
        let supported_hardware_filters =
            vec!["deinterlace_vaapi".to_string(), "tonemap_vaapi".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        assert_eq!(
            hls_video_filter_chain(&context),
            vec![
                "format=p010,hwupload,deinterlace_vaapi=rate=frame".to_string(),
                "tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709:extra_hw_frames=32".to_string(),
            ]
        );
    }

    #[test]
    fn filter_chain_normalizes_anamorphic_sources() {
        let mut source_video = source_video();
        source_video.is_anamorphic = Some(true);

        assert_eq!(
            hls_video_filter_chain(&context(Some(&source_video))),
            vec!["setsar=1".to_string()]
        );
    }

    #[test]
    fn filter_chain_transposes_rotated_sources_after_disabling_autorotate() {
        let mut source_video = source_video();
        source_video.rotation_degrees = Some(270);

        assert!(hls_source_video_requires_noautorotate(Some(&source_video)));
        assert_eq!(
            hls_video_filter_chain(&context(Some(&source_video))),
            vec!["transpose=clock".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_half_turn_filters_for_reversal_rotation() {
        let mut source_video = source_video();
        source_video.rotation_degrees = Some(180);

        assert_eq!(
            hls_video_filter_chain(&context(Some(&source_video))),
            vec!["hflip".to_string(), "vflip".to_string()]
        );
    }

    #[test]
    fn filter_chain_uses_software_tonemap_only_when_tonemapx_is_available() {
        let mut source_video = source_video();
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_software_tonemap_hdr_to_sdr = true;
        let supported_software_filters = vec!["tonemapx".to_string()];
        context.supported_software_filters = &supported_software_filters;

        let filters = hls_video_filter_chain(&context);

        assert!(filters.iter().any(|filter| filter.starts_with("tonemapx=")));
    }

    #[test]
    fn filter_chain_uses_zscale_tonemap_when_tonemapx_is_unavailable() {
        let mut source_video = source_video();
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_software_tonemap_hdr_to_sdr = true;
        let supported_software_filters = vec!["zscale".to_string(), "tonemap".to_string()];
        context.supported_software_filters = &supported_software_filters;

        let filters = hls_video_filter_chain(&context);

        assert!(filters.iter().any(|filter| filter.starts_with("zscale=")));
    }

    #[test]
    fn filter_chain_avoids_zscale_tonemap_for_dolby_vision_sources() {
        let mut source_video = source_video();
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        source_video.color_range_type = Some("dovi".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.can_software_tonemap_hdr_to_sdr = true;
        let supported_software_filters = vec!["zscale".to_string(), "tonemap".to_string()];
        context.supported_software_filters = &supported_software_filters;

        let filters = hls_video_filter_chain(&context);

        assert!(filters.is_empty());
    }

    #[test]
    fn filter_chain_does_not_fallback_to_software_tonemap_for_hardware_only_capability() {
        let mut source_video = source_video();
        source_video.bit_depth = Some(10);
        source_video.color_range = Some("hdr".to_string());
        let mut context = context(Some(&source_video));
        context.tone_map_hdr_to_sdr = true;
        context.can_tonemap_hdr_to_sdr = true;
        context.active_hardware_acceleration = Some(MediaHardwareAcceleration::Nvenc);
        let supported_hardware_filters = vec!["scale_cuda".to_string()];
        context.supported_hardware_filters = &supported_hardware_filters;

        let filters = hls_video_filter_chain(&context);

        assert!(!filters.iter().any(|filter| filter.starts_with("tonemapx=")));
        assert!(filters.is_empty());
    }
}
