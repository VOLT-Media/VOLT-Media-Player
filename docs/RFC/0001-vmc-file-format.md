# RFC 0001: Volt Media Container (`.vmc`)

- Status: Draft
- Date: 2026-04-11
- Target Format: `VMC/1`

## Abstract

This RFC defines the Volt Media Container (`.vmc`), a strict, seekable, on-demand media container for Volt.

`VMC/1` is designed to be:

- highly structured
- simple to parse correctly
- explicit about standards usage
- strict about canonical metadata
- practical for modern media playback

It is not designed to be universal, backward compatible, or broadcast-oriented.

## Motivation

Existing containers tend to accumulate complexity from trying to serve many incompatible goals at once:

- legacy playback compatibility
- broadcast transport constraints
- editing and interchange
- partial-file recovery
- streaming fragmentation
- decades of codec-specific quirks

Volt does not need that entire surface area for its first container format.

Volt needs a container that has:

- one strong path instead of many optional ones
- one canonical timestamp model
- one required index
- explicit metadata standards
- an obvious place for trickplay and playback-oriented side data

## Goals

`VMC/1` aims to provide:

- deterministic on-disk structure
- predictable seeking
- explicit validation rules
- codec extensibility without structural ambiguity
- explicit video signal metadata
- built-in track relationships for multiview, layered, and spatial media
- built-in chapter support
- built-in poster art support
- built-in trickplay support
- built-in supplemental metadata support
- built-in optional intro timing support

## Non-Goals

`VMC/1` does not target:

- live transport
- fragmented adaptive streaming
- editing workflows
- partial-file repair
- generalized archival interchange
- compatibility with legacy players

## Normative Language

The key words `MUST`, `MUST NOT`, `REQUIRED`, `SHOULD`, `SHOULD NOT`, and `MAY` in this document are to be interpreted as described in RFC 2119 and RFC 8174.

## File Identification

- Format name: `VMC/1`
- File extension: `.vmc`
- Provisional media type: `application/vnd.volt.vmc`

## Standards Profile

`VMC/1` intentionally adopts explicit external standards.

### Metadata Standards

- `ISO 639-3`
  All language-bearing metadata and track language fields are stored as canonical lowercase three-letter codes such as `eng`, `spa`, and `jpn`.
- `ISO 8601-1:2019`
  Human-readable metadata timestamps are stored as canonical UTC strings in the form `YYYY-MM-DDTHH:MM:SS.sssssssssZ`.

Writers MAY accept `ISO 639-1` language inputs such as `en` at the API boundary, but they MUST normalize them to canonical `ISO 639-3` before serialization.

### Compression Standard

- `Zstandard`, as standardized by RFC 8878

Metadata, track table, track relationships, chapters, supplemental metadata, attachments, and index sections MUST use Zstandard section compression.

In `VMC/1`, the section header `compression` field identifies the compression algorithm, not the encoder compression level.

`compression = 1` therefore means "this section is encoded with Zstandard", not "this section used Zstandard level 1".

The Zstandard compression level is not serialized in `VMC/1`. Readers MUST accept any valid Zstandard-compressed section payload. Writers SHOULD default to Zstandard level `3` for structured sections unless a more specific Volt implementation policy overrides it.

### Artwork Standards

- `AVIF`

Poster art and trickplay images are stored as complete AVIF payloads. Each AVIF payload MUST declare the `avif` or `avis` brand in its `ftyp` box.

### Video Signal Standards

- `ITU-T H.273` / `ISO/IEC 23091-2`
  `VMC/1` uses these code points for `color_primaries`, `transfer_characteristics`, and `matrix_coefficients`.
- `SMPTE ST 2086`
  `VMC/1` uses this model for mastering display metadata.

`VMC/1` requires video-track signal metadata to be serialized in the track table. Readers MUST be able to inspect SDR/HDR signaling, static HDR metadata, and Dolby Vision summary data without parsing codec sample payloads.

### Codec Standards

- `H.264`: ITU-T H.264 / ISO/IEC 14496-10
- `AVCDecoderConfigurationRecord`: ISO/IEC 14496-15

This RFC defines `h264` as the mandatory baseline video codec for general-purpose interoperability.

## Binary Conventions

- All container integer fields are little-endian.
- All floating-point fields are IEEE 754 binary32 little-endian.
- Codec payloads retain their own codec-defined byte and bit ordering.
- All UTF-8 strings are stored without a trailing NUL byte.
- All reserved fields MUST be set to zero by writers and MUST be rejected if non-zero by strict readers.

## Timestamp Model

All serialized machine timestamps in `VMC/1` are unsigned nanoseconds on a normalized container timeline.

Timestamp normalization rules:

- writers MUST shift source timestamps as needed so the minimum serialized `decode_timestamp_ns` across all media samples in the file is `0`
- negative source timestamps MUST NOT be serialized directly
- differing `decode_timestamp_ns` and `presentation_timestamp_ns` values represent decode-versus-presentation reordering, including B-frame reordering
- chapter timestamps, `intro_range`, and all other timeline-facing timestamps are expressed on this same normalized non-negative timeline

## Top-Level File Model

A `.vmc` file consists of:

1. fixed file header
2. metadata section
3. track table section
4. optional track relationships section
5. optional chapters section
6. optional supplemental metadata section
7. optional attachments section
8. optional poster section
9. media sample region
10. optional trickplay section
11. index section
12. fixed file footer

The section order is fixed.

No other top-level sections or free-form regions are valid in `VMC/1`.

## Top-Level Layout Rules

Top-level regions in a `.vmc` file MUST be contiguous and MUST NOT overlap.

`VMC/1` does not define:

- padding regions
- junk regions
- free-space reservation regions
- recovery records
- alternate indexes
- duplicate metadata blocks

No bytes may appear before the fixed file header, between top-level regions, or after the fixed file footer.

## Profiles

`VMC/1` defines one profile:

- `OnDemand` = `1`

No other profile value is valid in `VMC/1`.

## Header

The fixed file header is 184 bytes long.

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 8 | `magic` | bytes | MUST equal `VOLTMC01` |
| 8 | 2 | `version_major` | `u16` | MUST equal `1` |
| 10 | 2 | `version_minor` | `u16` | MUST equal `0` for this RFC |
| 12 | 2 | `profile` | `u16` | MUST equal `1` (`OnDemand`) |
| 14 | 2 | `flags` | `u16` | MUST be zero |
| 16 | 8 | `metadata_offset` | `u64` | Section start |
| 24 | 8 | `metadata_length` | `u64` | Full section length including section header |
| 32 | 8 | `track_table_offset` | `u64` | Section start |
| 40 | 8 | `track_table_length` | `u64` | Full section length including section header |
| 48 | 8 | `track_relationships_offset` | `u64` | Section start, or zero when absent |
| 56 | 8 | `track_relationships_length` | `u64` | Full section length including section header, or zero when absent |
| 64 | 8 | `chapters_offset` | `u64` | Section start, or zero when absent |
| 72 | 8 | `chapters_length` | `u64` | Full section length including section header, or zero when absent |
| 80 | 8 | `supplemental_metadata_offset` | `u64` | Section start, or zero when absent |
| 88 | 8 | `supplemental_metadata_length` | `u64` | Full section length including section header, or zero when absent |
| 96 | 8 | `attachments_offset` | `u64` | Section start, or zero when absent |
| 104 | 8 | `attachments_length` | `u64` | Full section length including section header, or zero when absent |
| 112 | 8 | `poster_offset` | `u64` | Section start, or zero when absent |
| 120 | 8 | `poster_length` | `u64` | Full section length including section header, or zero when absent |
| 128 | 8 | `sample_data_offset` | `u64` | First sample block |
| 136 | 8 | `sample_data_length` | `u64` | Total serialized media sample region length in bytes |
| 144 | 8 | `sample_count` | `u64` | Number of media sample blocks |
| 152 | 8 | `trickplay_offset` | `u64` | Section start, or zero when absent |
| 160 | 8 | `trickplay_length` | `u64` | Full section length including section header, or zero when absent |
| 168 | 8 | `index_offset` | `u64` | Section start |
| 176 | 8 | `index_length` | `u64` | Full section length including section header |

If the track relationships section is absent, `track_relationships_offset` and `track_relationships_length` MUST both be zero.

If the chapters section is absent, `chapters_offset` and `chapters_length` MUST both be zero.

If the supplemental metadata section is absent, `supplemental_metadata_offset` and `supplemental_metadata_length` MUST both be zero.

If the attachments section is absent, `attachments_offset` and `attachments_length` MUST both be zero.

If the poster section is absent, `poster_offset` and `poster_length` MUST both be zero.

If the trickplay section is absent, `trickplay_offset` and `trickplay_length` MUST both be zero.

The header values MUST describe a contiguous layout:

- `metadata_offset` MUST equal `184`
- `track_table_offset` MUST equal `metadata_offset + metadata_length`
- if `track_relationships_offset != 0`, then `track_relationships_offset` MUST equal `track_table_offset + track_table_length`
- if `track_relationships_offset == 0`, then the next present optional pre-sample section, if any, MUST begin at `track_table_offset + track_table_length`
- if `chapters_offset != 0`, then `chapters_offset` MUST equal the byte immediately following the track relationships section when present, otherwise the byte immediately following the track table section
- if `chapters_offset == 0`, then the next present optional pre-sample section, if any, MUST begin at the byte immediately following the track relationships section when present, otherwise the byte immediately following the track table section
- if `supplemental_metadata_offset != 0`, then it MUST equal the byte immediately following the chapters section when present, otherwise the byte immediately following the track relationships section when present, otherwise the byte immediately following the track table section
- if `attachments_offset != 0`, then it MUST equal the byte immediately following the supplemental metadata section when present, otherwise the byte immediately following the chapters section when present, otherwise the byte immediately following the track relationships section when present, otherwise the byte immediately following the track table section
- if `poster_offset != 0`, then it MUST equal the byte immediately following the attachments section when present, otherwise the byte immediately following the supplemental metadata section when present, otherwise the byte immediately following the chapters section when present, otherwise the byte immediately following the track relationships section when present, otherwise the byte immediately following the track table section
- `sample_data_offset` MUST equal the byte immediately following the poster section when present, otherwise the byte immediately following the attachments section when present, otherwise the byte immediately following the supplemental metadata section when present, otherwise the byte immediately following the chapters section when present, otherwise the byte immediately following the track relationships section when present, otherwise the byte immediately following the track table section
- `sample_data_length` MUST equal the byte length from `sample_data_offset` to `trickplay_offset` when the trickplay section is present, otherwise the byte length from `sample_data_offset` to `index_offset`
- if `trickplay_offset != 0`, then `trickplay_offset` MUST equal the byte immediately following the final sample block
- if `trickplay_offset == 0`, then `index_offset` MUST equal the byte immediately following the final sample block
- if `trickplay_offset != 0`, then `index_offset` MUST equal `trickplay_offset + trickplay_length`

## Section Header

Each structured section begins with a 28-byte section header.

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 8 | `magic` | bytes | Section-specific magic |
| 8 | 2 | `compression` | `u16` | Algorithm id: `0 = none`, `1 = zstd` |
| 10 | 2 | `reserved` | `u16` | MUST be zero |
| 12 | 8 | `uncompressed_length` | `u64` | Payload length after decompression |
| 20 | 8 | `stored_length` | `u64` | Payload length as stored on disk |

Defined section magics:

- metadata: `VMCMETA1`
- track table: `VMCTRAK1`
- track relationships: `VMCRELS1`
- chapters: `VMCCHAP1`
- supplemental metadata: `VMCSUPP1`
- attachments: `VMCATCH1`
- poster: `VMCPOST1`
- trickplay: `VMCTRKP1`
- index: `VMCINDX1`

Section header values are fixed by section type:

- the metadata section MUST use `magic = VMCMETA1` and `compression = 1`
- the track table section MUST use `magic = VMCTRAK1` and `compression = 1`
- the track relationships section MUST use `magic = VMCRELS1` and `compression = 1`
- the chapters section MUST use `magic = VMCCHAP1` and `compression = 1`
- the supplemental metadata section MUST use `magic = VMCSUPP1` and `compression = 1`
- the attachments section MUST use `magic = VMCATCH1` and `compression = 1`
- the poster section MUST use `magic = VMCPOST1` and `compression = 0`
- the trickplay section MUST use `magic = VMCTRKP1` and `compression = 0`
- the index section MUST use `magic = VMCINDX1` and `compression = 1`

## Footer

The fixed file footer is 104 bytes long.

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 8 | `magic` | bytes | MUST equal `VMCFTR01` |
| 8 | 8 | `sample_count` | `u64` | Must match header |
| 16 | 8 | `index_offset` | `u64` | Must match header |
| 24 | 8 | `index_length` | `u64` | Must match header |
| 32 | 2 | `digest_algorithm_id` | `u16` | Registry below |
| 34 | 2 | `reserved` | `u16` | MUST be zero |
| 36 | 4 | `digest_length` | `u32` | Number of valid bytes in `file_digest` |
| 40 | 64 | `file_digest` | bytes | Digest over all bytes before the footer |

The footer digest is computed over every byte from file offset `0` through the byte immediately preceding the fixed file footer.

Digest algorithm ids:

- `1 = sha-256`

Digest algorithm ids in the range `2` through `0x7FFF` are reserved for future standard `VMC` versions.

Digest algorithm ids in the range `0x8000` through `0xFFFF` are private-use.

In `VMC/1.0`, writers MUST use `digest_algorithm_id = 1` and `digest_length = 32`.

When `digest_length` is less than `64`, the remaining unused bytes in `file_digest` MUST be zero.

The fixed file footer MUST begin at `index_offset + index_length`.

## Metadata Section

The metadata section MUST use `compression = 1` (`zstd`).

The metadata section payload is a typed field list.

### Metadata Section Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `field_count` | `u16` | Number of metadata fields |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | variable | `fields` | repeated | See metadata field record |

Each metadata field record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `field_id` | `u16` | Registry below |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | 4 | `value_length` | `u32` | Length of `value` |
| 8 | variable | `value` | bytes | Field value |

Metadata fields MUST be sorted by ascending `field_id`. A given `field_id` MUST NOT appear more than once.

Defined metadata fields:

| Field ID | Name | Value Type | Notes |
|---:|---|---|---|
| `0x0001` | `title` | UTF-8 string | Optional |
| `0x0002` | `summary` | UTF-8 string | Optional |
| `0x0003` | `originator` | UTF-8 string | Optional |
| `0x0004` | `copyright_notice` | UTF-8 string | Optional |
| `0x0005` | `primary_language` | ASCII string | Canonical `ISO 639-3` |
| `0x0006` | `created_at` | ASCII string | Canonical `ISO 8601-1:2019` UTC |
| `0x0007` | `modified_at` | ASCII string | Canonical `ISO 8601-1:2019` UTC |
| `0x0008` | `published_at` | ASCII string | Canonical `ISO 8601-1:2019` UTC |
| `0x0009` | `external_references` | bytes | Structured payload defined below |

Metadata field values are constrained as follows:

- `title`, `summary`, `originator`, and `copyright_notice` MUST be valid UTF-8 and MUST be non-empty if present
- `primary_language` MUST be exactly three lowercase ASCII bytes and MUST be a canonical `ISO 639-3` code
- `created_at`, `modified_at`, and `published_at` MUST be ASCII and MUST use the canonical UTC timestamp form defined by this RFC
- `external_references`, when present, MUST use the structured payload defined below

The metadata section payload contains only the `field_count`, `reserved`, and exactly `field_count` metadata field records defined above.

Metadata field ids outside this registry are not valid in `VMC/1.0`.

### External References Metadata Field

The `external_references` metadata field is optional.

It stores advisory identity references to external media catalogs and identifier systems. These references do not affect playback semantics.

The `external_references` field value uses this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `reference_count` | `u16` | Number of external reference records |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | variable | `references` | repeated | See external reference record |

Each external reference record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `entity_kind` | `u16` | Registry below |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | variable | `system` | length-prefixed ASCII | Registry below |
| variable | variable | `value` | length-prefixed ASCII | Canonical external id |

`system` and `value` use `u32 length` followed by `length` bytes.

External reference records MUST be sorted by ascending `system`, then ascending `entity_kind`. A given `(system, entity_kind)` pair MUST NOT appear more than once.

`entity_kind` values:

- `1 = movie`
- `2 = series`
- `3 = season`
- `4 = episode`
- `5 = anime`
- `6 = anime-episode`
- `7 = special`
- `8 = collection`

Standard `system` values defined by RFC 0001:

- `imdb`
- `tvdb`
- `tmdb`
- `anidb`

Private-use `system` values are also valid if they begin with `x-`.

`system` values MUST be lowercase ASCII and MUST match the pattern `[a-z0-9][a-z0-9.-]*`.

Standard `system` value formats:

- `imdb`
  `value` MUST be `tt` followed by one or more ASCII decimal digits.
- `tvdb`
  `value` MUST be one or more ASCII decimal digits.
- `tmdb`
  `value` MUST be one or more ASCII decimal digits.
- `anidb`
  `value` MUST be one or more ASCII decimal digits.

Private-use `system` value formats are implementation-defined, but `value` MUST be non-empty ASCII with no leading or trailing whitespace.

## Track Table Section

The track table section MUST use `compression = 1` (`zstd`).

### Track Table Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `track_count` | `u32` | Number of tracks |
| 4 | variable | `tracks` | repeated | See track record |

Each track record has this common layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `track_id` | `u32` | Unique within file |
| 4 | 1 | `track_type` | `u8` | Registry below |
| 5 | 3 | `reserved` | bytes | MUST be zero |
| 8 | 2 | `flags` | `u16` | Track disposition and role flags |
| 10 | 2 | `reserved` | `u16` | MUST be zero |
| 12 | 8 | `track_duration_ns` | `u64` | Authoritative per-track duration summary |
| 20 | variable | `codec_id` | length-prefixed UTF-8 | Lowercase registry token |
| variable | variable | `name` | optional length-prefixed UTF-8 | Optional |
| variable | variable | `language` | optional length-prefixed ASCII | Canonical `ISO 639-3` |
| variable | variable | `codec_private` | length-prefixed bytes | Codec configuration |
| variable | variable | `type_specific` | bytes | Defined by `track_type` |
| variable | 2 | `track_extension_count` | `u16` | Number of common track extensions |
| variable | 2 | `reserved` | `u16` | MUST be zero |
| variable | variable | `track_extensions` | repeated | See track extension record |

`codec_id`, `name`, `language`, and `codec_private` use these encodings:

- length-prefixed string/blob: `u32 length` followed by `length` bytes
- optional string: `u8 present`, where `0 = absent` and `1 = present`; when present, it is followed by a length-prefixed string

Type-specific payloads:

- video
  - see `Video Track Payload`
- audio
  - see `Audio Track Payload`
- subtitle
  - `reserved[8]`
- auxiliary visual
  - see `Auxiliary Visual Track Payload`
- timed spatial data
  - see `Timed Spatial Data Track Payload`
- scene representation
  - see `Scene Representation Track Payload`

`track_type` values:

- `1 = video`
- `2 = audio`
- `3 = subtitle`
- `4 = auxiliary_visual`
- `5 = timed_spatial_data`
- `6 = scene_representation`

Track `flags` use this registry:

- bit 0: `default`
- bit 1: `forced`
- bit 2: `hearing_impaired`
- bit 3: `visual_impaired`
- bit 4: `commentary`
- bit 5: `lyrics`
- bit 6: `karaoke`
- bit 7: `original`
- bit 8: `dub`

All other bits MUST be zero.

Track duration summary rule:

- `track_duration_ns` is the span from the earliest presentation timestamp in the track to the latest `presentation_timestamp_ns + duration_ns` value in the same track

### Common Track Extension Record

Each common track extension record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `extension_id` | `u16` | Registry below |
| 2 | 2 | `version` | `u16` | Per-extension payload version |
| 4 | 4 | `value_length` | `u32` | Length of `value` |
| 8 | variable | `value` | bytes | Extension payload |

Common track extension records MUST be sorted by ascending `extension_id`. A given `extension_id` MUST NOT appear more than once within the same track.

`VMC/1.0` defines these common track extension ids:

- `0x0001` = `codec_profile_level_summary`
- `0x0002` = `display_transform_summary`
- `0x0003` = `audio_channel_map`
- `0x0004` = `resource_references`
- `0x0005` = `view_identity_summary`
- `0x0006` = `packed_layout_summary`
- `0x0007` = `camera_calibration_summary`
- `0x0008` = `depth_model_summary`
- `0x0009` = `alpha_mask_summary`
- `0x000A` = `multiview_track_summary`

Common track extension ids in the range `0x000B` through `0x7FFF` are reserved for future standard `VMC` specifications.

Common track extension ids in the range `0x8000` through `0xFFFF` are private-use.

Unknown private-use common track extension ids are valid in `VMC/1.0` and MUST be skipped by readers that do not understand them.

Writers that remux an existing `.vmc` file SHOULD preserve unknown private-use common track extension records byte-for-byte.

#### `codec_profile_level_summary` Extension

For `extension_id = 0x0001`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | variable | `profile` | length-prefixed ASCII | Required non-empty token |
| variable | variable | `level` | optional length-prefixed ASCII | Optional |
| variable | variable | `tier` | optional length-prefixed ASCII | Optional |
| variable | variable | `constraints` | optional length-prefixed ASCII | Optional |

`profile` uses a required length-prefixed ASCII string.

`level`, `tier`, and `constraints` use the optional string encoding already defined for track records.

When present, `profile`, `level`, `tier`, and `constraints` MUST match the pattern `[a-z0-9][a-z0-9.+-]*`.

This extension is a human-readable codec-family summary for fast inspection. It does not replace `codec_private`.

`codec_profile_level_summary` is valid for all track types.

#### `display_transform_summary` Extension

For `extension_id = 0x0002`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `rotation_degrees_cw` | `u16` | `0`, `90`, `180`, or `270` |
| 2 | 1 | `horizontal_mirror` | `u8` | `0 = no`, `1 = yes` |
| 3 | 1 | `vertical_mirror` | `u8` | `0 = no`, `1 = yes` |
| 4 | 4 | `reserved` | `u32` | MUST be zero |

`display_transform_summary` is valid only for `video` tracks.

`VMC/1.0` normalizes display transforms to rotation-plus-mirroring. Arbitrary affine matrices are not defined by RFC 0001.

#### `audio_channel_map` Extension

For `extension_id = 0x0003`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `channel_count` | `u16` | Number of channel labels |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | variable | `channel_labels` | repeated `u16` | One label per channel in coded order |

`audio_channel_map` is valid only for `audio` tracks.

When present, it defines the exact channel order for the audio track.

`audio_channel_map` `channel_labels` use the same registry as `speaker_mask` bit positions:

- `0 = front-left`
- `1 = front-right`
- `2 = front-center`
- `3 = lfe1`
- `4 = back-left`
- `5 = back-right`
- `6 = back-center`
- `7 = side-left`
- `8 = side-right`
- `9 = top-front-left`
- `10 = top-front-center`
- `11 = top-front-right`
- `12 = top-back-left`
- `13 = top-back-center`
- `14 = top-back-right`
- `15 = wide-left`
- `16 = wide-right`
- `17 = surround-direct-left`
- `18 = surround-direct-right`
- `19 = lfe2`

#### `resource_references` Extension

For `extension_id = 0x0004`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `resource_count` | `u32` | Number of referenced attachment resources |
| 4 | variable | `resource_ids` | repeated `u32` | Sorted ascending |

`resource_references` is valid for all track types.

It binds a track to resources stored in the attachments section, such as subtitle fonts, calibration blobs, or future scene resources.

#### `view_identity_summary` Extension

For `extension_id = 0x0005`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `view_index` | `u16` | Zero-based view index, or `0xFFFF` when not numbered |
| 2 | 2 | `semantic_role` | `u16` | Registry below |
| 4 | 2 | `flags` | `u16` | Bitfield below |
| 6 | 2 | `reserved` | `u16` | MUST be zero |

`view_identity_summary` is valid for `video`, `auxiliary_visual`, and `scene_representation` tracks.

`semantic_role` values:

- `0 = unspecified`
- `1 = mono`
- `2 = left`
- `3 = right`
- `4 = center`
- `5 = hero`
- `6 = auxiliary`

`flags` bits:

- bit 0: `default_view`

All other bits MUST be zero.

#### `packed_layout_summary` Extension

For `extension_id = 0x0006`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `packing_mode` | `u16` | Registry below |
| 2 | 2 | `eye_order` | `u16` | Registry below |
| 4 | 4 | `per_view_width` | `u32` | `0` when unavailable |
| 8 | 4 | `per_view_height` | `u32` | `0` when unavailable |

`packed_layout_summary` is valid only for `video` tracks.

`packing_mode` values:

- `1 = side_by_side_half`
- `2 = side_by_side_full`
- `3 = top_bottom_half`
- `4 = top_bottom_full`
- `5 = frame_sequential`

`eye_order` values:

- `0 = unspecified`
- `1 = left_first`
- `2 = right_first`

#### `camera_calibration_summary` Extension

For `extension_id = 0x0007`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `calibration_kind` | `u16` | Registry below |
| 2 | 2 | `reference_space` | `u16` | Registry below |
| 4 | 2 | `calibrated_view_count` | `u16` | Number of views covered, or `0` when unspecified |
| 6 | 2 | `reserved` | `u16` | MUST be zero |

`camera_calibration_summary` is valid for `video`, `auxiliary_visual`, and `timed_spatial_data` tracks.

`calibration_kind` values:

- `1 = static_intrinsics`
- `2 = static_extrinsics`
- `3 = time_varying_pose`
- `4 = time_varying_calibration`

`reference_space` values:

- `0 = unspecified`
- `1 = camera_local`
- `2 = rig_local`
- `3 = world`

#### `depth_model_summary` Extension

For `extension_id = 0x0008`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `depth_kind` | `u16` | Registry below |
| 2 | 2 | `units_kind` | `u16` | Registry below |
| 4 | 4 | `near_value` | `float32` | `0` when unavailable |
| 8 | 4 | `far_value` | `float32` | `0` when unavailable |

`depth_model_summary` is valid for `video` and `auxiliary_visual` tracks.

`depth_kind` values:

- `1 = linear_depth`
- `2 = inverse_depth`
- `3 = disparity`
- `4 = normalized_depth`
- `5 = occupancy`

`units_kind` values:

- `0 = unspecified`
- `1 = meters`
- `2 = millimeters`
- `3 = normalized`
- `4 = pixels`

#### `alpha_mask_summary` Extension

For `extension_id = 0x0009`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `alpha_kind` | `u16` | Registry below |
| 2 | 2 | `flags` | `u16` | Bitfield below |
| 4 | 4 | `reserved` | `u32` | MUST be zero |

`alpha_mask_summary` is valid for `video` and `auxiliary_visual` tracks.

`alpha_kind` values:

- `1 = alpha`
- `2 = binary_mask`
- `3 = confidence_mask`
- `4 = occupancy_mask`

`flags` bits:

- bit 0: `premultiplied`
- bit 1: `invert_polarity`

All other bits MUST be zero.

#### `multiview_track_summary` Extension

For `extension_id = 0x000A`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `view_count` | `u16` | Number of views carried inside this track |
| 2 | 2 | `default_view_index` | `u16` | `0xFFFF` when unspecified |
| 4 | 2 | `stereo_mode` | `u16` | Registry below |
| 6 | 2 | `reserved` | `u16` | MUST be zero |

`multiview_track_summary` is valid only for `video` tracks.

`stereo_mode` values:

- `0 = unspecified`
- `1 = mono`
- `2 = stereo`
- `3 = multiview`

### Audio Track Payload

For `track_type = 2` (`audio`), `type_specific` is a fixed 44-byte structure:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `sample_rate_hz` | `u32` | Decoded output sample rate |
| 4 | 2 | `channel_count` | `u16` | Number of decoded channels |
| 6 | 2 | `reserved` | `u16` | MUST be zero |
| 8 | 8 | `speaker_mask` | `u64` | Speaker-position mask defined below, or `0` when unavailable |
| 16 | 4 | `bitrate_window_ms` | `u32` | Registry below |
| 20 | 8 | `bitrate_avg_bps` | `u64` | `0` when unavailable |
| 28 | 8 | `bitrate_min_bps` | `u64` | `0` when unavailable |
| 36 | 8 | `bitrate_max_bps` | `u64` | `0` when unavailable |

`speaker_mask` bit positions:

- bit 0: `front-left`
- bit 1: `front-right`
- bit 2: `front-center`
- bit 3: `lfe1`
- bit 4: `back-left`
- bit 5: `back-right`
- bit 6: `back-center`
- bit 7: `side-left`
- bit 8: `side-right`
- bit 9: `top-front-left`
- bit 10: `top-front-center`
- bit 11: `top-front-right`
- bit 12: `top-back-left`
- bit 13: `top-back-center`
- bit 14: `top-back-right`
- bit 15: `wide-left`
- bit 16: `wide-right`
- bit 17: `surround-direct-left`
- bit 18: `surround-direct-right`
- bit 19: `lfe2`

Bits `20` through `63` are reserved and MUST be zero in `VMC/1.0`.

`bitrate_window_ms` values:

- `0 = unavailable`
- `1000 = 1 second aligned bitrate windows`

Audio bitrate summary rules:

- `bitrate_avg_bps` is the average payload bitrate over the full track duration, computed from sample payload bytes only and excluding container overhead
- `bitrate_min_bps` and `bitrate_max_bps` are computed over non-empty windows of length `bitrate_window_ms`, aligned to the start of the track timeline, using sample payload bytes only and excluding container overhead
- when `speaker_mask` is non-zero, the number of set bits MUST equal `channel_count`
- when `audio_channel_map` is present, its `channel_count` MUST equal `channel_count`
- when `speaker_mask` is non-zero and `audio_channel_map` is absent, channel order is the ascending order of set `speaker_mask` bit positions

### Auxiliary Visual Track Payload

For `track_type = 4` (`auxiliary_visual`), `type_specific` is a fixed 16-byte structure:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `auxiliary_kind` | `u16` | Registry below |
| 2 | 2 | `sample_model` | `u16` | Registry below |
| 4 | 4 | `width` | `u32` | `0` when not raster-like |
| 8 | 4 | `height` | `u32` | `0` when not raster-like |
| 12 | 1 | `bits_per_channel` | `u8` | `0` when unavailable |
| 13 | 1 | `component_count` | `u8` | `0` when unavailable |
| 14 | 2 | `reserved` | `u16` | MUST be zero |

`auxiliary_kind` values:

- `1 = depth`
- `2 = alpha`
- `3 = mask`
- `4 = disparity`
- `5 = occupancy`
- `6 = geometry_atlas`
- `7 = other`

`sample_model` values:

- `0 = unspecified`
- `1 = raster`
- `2 = atlas`
- `3 = other`

### Timed Spatial Data Track Payload

For `track_type = 5` (`timed_spatial_data`), `type_specific` is a fixed 8-byte structure:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `data_kind` | `u16` | Registry below |
| 2 | 2 | `scope_kind` | `u16` | Registry below |
| 4 | 4 | `reserved` | `u32` | MUST be zero |

`data_kind` values:

- `1 = camera_pose`
- `2 = camera_calibration`
- `3 = projection_metadata`
- `4 = view_metadata`
- `5 = spatial_interaction_metadata`
- `6 = scene_metadata`
- `7 = other`

`scope_kind` values:

- `0 = unspecified`
- `1 = single_track`
- `2 = relationship_group`
- `3 = file_global`
- `4 = other`

### Scene Representation Track Payload

For `track_type = 6` (`scene_representation`), `type_specific` is a fixed 8-byte structure:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `scene_kind` | `u16` | Registry below |
| 2 | 2 | `spatial_dimension_class` | `u16` | Registry below |
| 4 | 4 | `reserved` | `u32` | MUST be zero |

`scene_kind` values:

- `1 = multiview_depth`
- `2 = point_cloud`
- `3 = mesh`
- `4 = gaussian_splats`
- `5 = neural_field`
- `6 = other`

`spatial_dimension_class` values:

- `0 = unspecified`
- `1 = two_d`
- `2 = two_point_five_d`
- `3 = three_d`

### Video Track Payload

For `track_type = 1` (`video`), `type_specific` is a variable-length self-delimiting structure:

1. a fixed 116-byte `video_signal_core`
2. exactly `extension_count` extension records

#### Video Signal Core

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `width` | `u32` | Encoded width |
| 4 | 4 | `height` | `u32` | Encoded height |
| 8 | 4 | `pixel_aspect_ratio_num` | `u32` | Non-zero |
| 12 | 4 | `pixel_aspect_ratio_den` | `u32` | Non-zero |
| 16 | 4 | `frame_rate_num` | `u32` | Exact rational numerator, or `0` when variable or unknown |
| 20 | 4 | `frame_rate_den` | `u32` | Exact rational denominator, or `0` when variable or unknown |
| 24 | 1 | `scan_type` | `u8` | Registry below |
| 25 | 1 | `field_order` | `u8` | Registry below |
| 26 | 1 | `bits_per_channel` | `u8` | Decoded bit depth per component |
| 27 | 1 | `chroma_subsampling_horz` | `u8` | `0`, `1`, or `2` |
| 28 | 1 | `chroma_subsampling_vert` | `u8` | `0`, `1`, or `2` |
| 29 | 1 | `color_range` | `u8` | Registry below |
| 30 | 1 | `chroma_siting_horz` | `u8` | Registry below |
| 31 | 1 | `chroma_siting_vert` | `u8` | Registry below |
| 32 | 2 | `color_primaries` | `u16` | `H.273` code point |
| 34 | 2 | `transfer_characteristics` | `u16` | `H.273` code point |
| 36 | 2 | `matrix_coefficients` | `u16` | `H.273` code point |
| 38 | 2 | `video_signal_flags` | `u16` | Bitfield below |
| 40 | 4 | `primary_r_x` | `float32` | `0` when mastering metadata absent |
| 44 | 4 | `primary_r_y` | `float32` | `0` when mastering metadata absent |
| 48 | 4 | `primary_g_x` | `float32` | `0` when mastering metadata absent |
| 52 | 4 | `primary_g_y` | `float32` | `0` when mastering metadata absent |
| 56 | 4 | `primary_b_x` | `float32` | `0` when mastering metadata absent |
| 60 | 4 | `primary_b_y` | `float32` | `0` when mastering metadata absent |
| 64 | 4 | `white_point_x` | `float32` | `0` when mastering metadata absent |
| 68 | 4 | `white_point_y` | `float32` | `0` when mastering metadata absent |
| 72 | 4 | `max_luminance_cd_m2` | `float32` | `0` when mastering metadata absent |
| 76 | 4 | `min_luminance_cd_m2` | `float32` | `0` when mastering metadata absent |
| 80 | 2 | `max_cll_cd_m2` | `u16` | `0` when content light metadata absent |
| 82 | 2 | `max_fall_cd_m2` | `u16` | `0` when content light metadata absent |
| 84 | 4 | `bitrate_window_ms` | `u32` | Registry below |
| 88 | 8 | `bitrate_avg_bps` | `u64` | `0` when unavailable |
| 96 | 8 | `bitrate_min_bps` | `u64` | `0` when unavailable |
| 104 | 8 | `bitrate_max_bps` | `u64` | `0` when unavailable |
| 112 | 2 | `extension_count` | `u16` | Number of extension records |
| 114 | 2 | `reserved` | `u16` | MUST be zero |

#### Video Signal Extension Record

Each extension record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `extension_id` | `u16` | Registry below |
| 2 | 2 | `version` | `u16` | Per-extension payload version |
| 4 | 4 | `value_length` | `u32` | Length of `value` |
| 8 | variable | `value` | bytes | Extension payload |

Extension records MUST be sorted by ascending `extension_id`. A given `extension_id` MUST NOT appear more than once.

`scan_type` values:

- `0 = unspecified`
- `1 = progressive`
- `2 = interlaced`
- `3 = mixed`

`field_order` values:

- `0 = unspecified`
- `1 = progressive-or-none`
- `2 = top-field-first`
- `3 = bottom-field-first`
- `4 = mixed`

`color_range` values:

- `0 = unspecified`
- `1 = tv`
- `2 = pc`
- `3 = defined-by-matrix-transfer`

`chroma_siting_horz` values:

- `0 = unspecified`
- `1 = left`
- `2 = half`

`chroma_siting_vert` values:

- `0 = unspecified`
- `1 = top`
- `2 = half`

`video_signal_flags` bits:

- bit 0: `mastering_display_present`
- bit 1: `content_light_present`
- bit 2: `hdr10_plus_present`
- bit 3: `dolby_vision_present`
- bit 4: `alpha_present`

All other bits MUST be zero.

`bitrate_window_ms` values:

- `0 = unavailable`
- `1000 = 1 second aligned bitrate windows`

Frame-rate and bitrate summary rules:

- writers MUST serialize exact rational frame rates such as `24000/1001`, `25/1`, `30000/1001`, `50/1`, and `60000/1001` instead of rounded decimal approximations
- `bitrate_avg_bps` is the average payload bitrate over the full track duration, computed from sample payload bytes only and excluding container overhead
- `bitrate_min_bps` and `bitrate_max_bps` are computed over non-empty windows of length `bitrate_window_ms`, aligned to the start of the track timeline, using sample payload bytes only and excluding container overhead

The `video_signal_core` is the authoritative cross-codec summary of video signal metadata in `VMC/1.0`. Writers MUST populate it from the source container and codec signaling before writing the file. Readers MUST be able to inspect this block without parsing codec sample payloads.

### Video Signal Extension Registry

`VMC/1.0` defines these standard extension ids:

- `0x0001` = `dolby_vision_summary`

Extension ids in the range `0x0002` through `0x7FFF` are reserved for future standard `VMC` specifications.

Extension ids in the range `0x8000` through `0xFFFF` are private-use.

Unknown private-use extension ids are valid in `VMC/1.0` and MUST be skipped by readers that do not understand them.

Writers that remux an existing `.vmc` file SHOULD preserve unknown private-use extension records byte-for-byte.

#### `dolby_vision_summary` Extension

For `extension_id = 0x0001`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `profile_id` | `u16` | Dolby Vision profile identifier |
| 2 | 2 | `level_id` | `u16` | Dolby Vision level identifier |
| 4 | 2 | `bl_signal_compatibility_id` | `u16` | Dolby Vision compatibility identifier |
| 6 | 2 | `transport_kind` | `u16` | Registry below |
| 8 | 2 | `transport_flags` | `u16` | Bitfield below |
| 10 | 1 | `metadata_version_major` | `u8` | Dolby Vision metadata version major |
| 11 | 1 | `metadata_version_minor` | `u8` | Dolby Vision metadata version minor |
| 12 | 4 | `base_layer_track_id` | `u32` | `0` when same-track or not applicable |
| 16 | 4 | `enhancement_layer_track_id` | `u32` | `0` when absent or not applicable |
| 20 | 4 | `reserved` | `u32` | MUST be zero |

`transport_kind` values:

- `0 = unspecified`
- `1 = same-track in-band metadata`
- `2 = dual-track same-file signaling`
- `3 = separate enhancement-layer track`
- `4 = external sidecar signaling`
- `5 = codec-private-only signaling`
- `6 = other registered transport`

`transport_flags` bits:

- bit 0: `rpu_present`
- bit 1: `base_layer_present`
- bit 2: `enhancement_layer_present`

All other bits MUST be zero.

### HDR and Dolby Vision Summary Rules

`VMC/1.0` distinguishes SDR and HDR signaling at the track-table level:

- a track is `Dolby Vision` when `video_signal_flags` bit `3` is set
- a track is `HDR10+` when `video_signal_flags` bit `2` is set
- a track is `HLG` when `transfer_characteristics` is the `H.273` code point for `ARIB STD-B67`
- a track is `PQ` when `transfer_characteristics` is the `H.273` code point for `SMPTE ST 2084`
- a track is `HDR10` when it is `PQ`, `video_signal_flags` bit `3` is clear, and `video_signal_flags` bit `2` is clear
- a track is `SDR` when it is neither `Dolby Vision`, `HDR10+`, `HLG`, nor `PQ`

`VMC/1.0` also distinguishes scan formats at the track-table level:

- interlaced and progressive signaling are represented explicitly through `scan_type` and `field_order`
- international frame-rate families such as `25/1`, `50/1`, `30000/1001`, and `60000/1001` are represented exactly through `frame_rate_num` and `frame_rate_den`
- readers MUST NOT be required to infer interlaced-versus-progressive handling from codec payload scanning when the track table already declares it

Dolby Vision profile and transport discovery in `VMC/1.0` is explicit:

- a Dolby Vision track MUST carry one `dolby_vision_summary` extension
- `profile_id`, `level_id`, and `bl_signal_compatibility_id` are serialized in that extension
- `transport_kind` and `transport_flags` describe how Dolby Vision metadata and layers are carried
- readers MUST NOT be required to parse codec sample payloads to determine whether a track is Dolby Vision profile `5`, `7`, `8`, or another signaled profile, or whether the track uses same-track, dual-track, or enhancement-layer signaling

This track-table block is a summary layer, not a replacement for codec-carried dynamic metadata:

- Dolby Vision RPU data remains in codec payloads when the codec carries it
- HDR10+ dynamic metadata remains in codec payloads when the codec carries it
- `VMC/1.0` requires the track table to expose whether those metadata families are present, but it does not duplicate per-sample dynamic metadata outside the codec bitstream

This extension model is part of the long-term codec strategy for `VMC`:

- stable cross-codec facts stay in `video_signal_core`
- codec-family and transport-specific summaries live in extension records
- future codec families, HDR metadata systems, Dolby Vision revisions, and new transports add new extension ids or new extension versions instead of redefining the core layout
- video alpha support is surfaced directly through `video_signal_flags` bit `4`

Additional track constraints:

- `track_type` values other than `1`, `2`, `3`, `4`, `5`, and `6` are invalid in `VMC/1.0`
- `codec_id` MUST be ASCII lowercase, MUST be non-empty, and MUST satisfy one of these forms:
  - a registered codec token defined by this RFC
  - a private-use identifier beginning with `x-`
- `name`, when present, MUST be valid UTF-8 and MUST be non-empty
- `language`, when present, MUST be exactly three lowercase ASCII bytes and MUST be a canonical `ISO 639-3` code
- `track_duration_ns` MUST be greater than zero
- `video` `type_specific` MUST contain a valid `video_signal_core` followed by exactly `extension_count` self-delimiting extension records
- `audio` `type_specific` MUST be exactly `44` bytes
- `subtitle` `type_specific` MUST be exactly `8` bytes
- `auxiliary_visual` `type_specific` MUST be exactly `16` bytes
- `timed_spatial_data` `type_specific` MUST be exactly `8` bytes
- `scene_representation` `type_specific` MUST be exactly `8` bytes
- if `track_type` is `auxiliary_visual`, `timed_spatial_data`, or `scene_representation`, `codec_id` MUST be a private-use identifier beginning with `x-`
- `track_extension_count` MUST match the number of serialized common track extension records
- the track table payload contains only the `track_count` field followed by exactly `track_count` serialized track records
- no trailing bytes are valid in the track table payload

## Track Relationships Section

The track relationships section is optional.

If present, it MUST use `compression = 1` (`zstd`).

The track relationships section stores explicit cross-track relationships for one logical presentation or dependency set.

It is the primary topology layer for stereoscopic, multiview, projected, layered, auxiliary, and scene-oriented media in `VMC/1.0`.

`VMC/1.0` defines this section for:

- stereoscopic video pairings
- multiview video sets
- texture-plus-depth relationships
- base-and-enhancement layer relationships
- auxiliary visual pairings
- operating-point groupings
- projected media groupings
- scene-media groupings

`VMC/1.0` does not define this section for alternate full-quality encodes, bitrate ladders, or master-plus-proxy packaging.

### Track Relationships Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `group_count` | `u32` | Number of relationship groups |
| 4 | 4 | `reserved` | `u32` | MUST be zero |
| 8 | variable | `groups` | repeated | See relationship group record |

Each relationship group record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `group_id` | `u32` | Unique within the section |
| 4 | 2 | `group_kind` | `u16` | Registry below |
| 6 | 2 | `member_count` | `u16` | Number of member records |
| 8 | 4 | `primary_track_id` | `u32` | `0` when no primary anchor track is defined |
| 12 | 2 | `group_extension_count` | `u16` | Number of group extension records |
| 14 | 2 | `reserved` | `u16` | MUST be zero |
| 16 | variable | `members` | repeated | See relationship member record |
| variable | variable | `group_extensions` | repeated | See relationship group extension record |

Each relationship member record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `track_id` | `u32` | References track table |
| 4 | 2 | `member_role` | `u16` | Registry below |
| 6 | 2 | `dependency_flags` | `u16` | Bitfield below |

Each relationship group extension record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `extension_id` | `u16` | Registry below |
| 2 | 2 | `version` | `u16` | Per-extension payload version |
| 4 | 4 | `value_length` | `u32` | Length of `value` |
| 8 | variable | `value` | bytes | Extension payload |

`group_kind` values:

- `1 = stereo_pair`
- `2 = multiview_set`
- `3 = texture_depth_set`
- `4 = base_enhancement_set`
- `5 = auxiliary_visual_set`
- `6 = operating_point_set`
- `7 = projected_media_set`
- `8 = scene_media_set`

`member_role` values:

- `0 = unspecified`
- `1 = primary`
- `2 = secondary`
- `3 = left_view`
- `4 = right_view`
- `5 = center_view`
- `6 = hero_view`
- `7 = texture`
- `8 = depth`
- `9 = base_layer`
- `10 = enhancement_layer`
- `11 = auxiliary`
- `12 = alpha`
- `13 = mask`
- `14 = operating_point_candidate`
- `15 = pose_metadata`
- `16 = calibration_metadata`
- `17 = geometry`
- `18 = occupancy`
- `19 = scene`

`dependency_flags` bits:

- bit 0: `decode_depends_on_primary`
- bit 1: `present_with_primary`
- bit 2: `non_display_auxiliary`

All other bits MUST be zero.

Relationship group records MUST be sorted by ascending `group_id`.

Within a relationship group, member records MUST be sorted by ascending `track_id`. A given `track_id` MUST NOT appear more than once within the same group.

Within a relationship group, group extension records MUST be sorted by ascending `extension_id`. A given `extension_id` MUST NOT appear more than once within the same group.

A track MAY appear in more than one relationship group.

If `primary_track_id` is non-zero, it MUST reference one member of the same relationship group.

`VMC/1.0` defines these standard relationship group extension ids:

- `0x0001` = `presentation_model_summary`
- `0x0002` = `projection_summary`
- `0x0003` = `stereo_geometry_summary`
- `0x0004` = `operating_point_summary`
- `0x0005` = `scene_representation_summary`

Relationship group extension ids in the range `0x0006` through `0x7FFF` are reserved for future standard `VMC` specifications.

Relationship group extension ids in the range `0x8000` through `0xFFFF` are private-use.

Unknown private-use relationship group extension ids are valid in `VMC/1.0` and MUST be skipped by readers that do not understand them.

#### `presentation_model_summary` Extension

For `extension_id = 0x0001`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `presentation_class` | `u16` | Registry below |
| 2 | 2 | `view_count` | `u16` | Number of views in the logical presentation |
| 4 | 2 | `default_view_count` | `u16` | Number of views required for the default presentation |
| 6 | 2 | `default_primary_view_index` | `u16` | `0xFFFF` when unspecified |
| 8 | 2 | `flags` | `u16` | Bitfield below |
| 10 | 2 | `reserved` | `u16` | MUST be zero |

`presentation_class` values:

- `1 = two_d`
- `2 = stereo`
- `3 = multiview`
- `4 = three_dof`
- `5 = three_dof_plus`
- `6 = six_dof_limited`
- `7 = volumetric`

`flags` bits:

- bit 0: `head_locked_allowed`
- bit 1: `viewport_dependent`
- bit 2: `depth_enhanced`

All other bits MUST be zero.

#### `projection_summary` Extension

For `extension_id = 0x0002`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `projection_kind` | `u16` | Registry below |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | 4 | `horizontal_fov_mdeg` | `u32` | `0` when unavailable |
| 8 | 4 | `vertical_fov_mdeg` | `u32` | `0` when unavailable |

`projection_kind` values:

- `0 = unspecified`
- `1 = rectilinear`
- `2 = equirectangular`
- `3 = cubemap`
- `4 = fisheye`
- `5 = mesh_projection`
- `6 = other`

#### `stereo_geometry_summary` Extension

For `extension_id = 0x0003`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `eye_order` | `u16` | Registry below |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | 4 | `baseline_um` | `u32` | `0` when unavailable |
| 8 | 4 | `disparity_adjustment_q16_16` | `i32` | Signed fixed-point disparity adjustment |

`eye_order` values:

- `0 = unspecified`
- `1 = left_first`
- `2 = right_first`

#### `operating_point_summary` Extension

For `extension_id = 0x0004`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `default_operating_point_id` | `u16` | `0xFFFF` when unspecified |
| 2 | 2 | `operating_point_count` | `u16` | Number of operating points described by the group |
| 4 | 4 | `reserved` | `u32` | MUST be zero |

#### `scene_representation_summary` Extension

For `extension_id = 0x0005`, `version` MUST equal `1` and `value` MUST use this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `scene_kind` | `u16` | Registry below |
| 2 | 2 | `spatial_dimension_class` | `u16` | Registry below |
| 4 | 4 | `reserved` | `u32` | MUST be zero |

`scene_kind` values:

- `1 = multiview_depth`
- `2 = point_cloud`
- `3 = mesh`
- `4 = gaussian_splats`
- `5 = neural_field`
- `6 = other`

`spatial_dimension_class` values:

- `0 = unspecified`
- `1 = two_d`
- `2 = two_point_five_d`
- `3 = three_d`

`VMC/1.0` defines these structural group constraints:

- `stereo_pair`
  - MUST contain exactly `2` members
  - MUST contain exactly one `left_view` member and exactly one `right_view` member
  - all member tracks MUST be `video`
  - MUST carry exactly one `presentation_model_summary` extension with `presentation_class = stereo`
- `multiview_set`
  - MUST contain at least `1` member
  - all member tracks MUST be `video`
  - MUST carry exactly one `presentation_model_summary` extension whose `presentation_class` is `multiview`, `three_dof`, or `three_dof_plus`
- `texture_depth_set`
  - MUST contain at least `2` members
  - MUST contain at least one member with role `depth`
  - MUST contain at least one member with role `texture` or `primary`
  - all member tracks MUST be `video` or `auxiliary_visual`
- `base_enhancement_set`
  - MUST contain at least `2` members
  - MUST contain exactly one member with role `base_layer`
  - MUST contain at least one member with role `enhancement_layer`
  - all member tracks MUST be `video`, `auxiliary_visual`, or `scene_representation`
- `auxiliary_visual_set`
  - MUST contain at least `2` members
  - MUST contain exactly one member with role `primary`
  - MUST contain at least one member with role `auxiliary`, `alpha`, `mask`, or `depth`
  - all member tracks MUST be `video`, `auxiliary_visual`, or `scene_representation`
- `operating_point_set`
  - MUST contain at least `1` member
  - all member tracks MUST be `video`, `auxiliary_visual`, or `scene_representation`
- `projected_media_set`
  - MUST contain at least `1` member
  - MUST carry exactly one `presentation_model_summary` extension
  - MUST carry exactly one `projection_summary` extension
  - all member tracks MUST be `video`, `auxiliary_visual`, or `timed_spatial_data`
- `scene_media_set`
  - MUST contain at least `1` member with role `scene`
  - MUST carry exactly one `presentation_model_summary` extension whose `presentation_class` is `volumetric` or `six_dof_limited`
  - MUST carry exactly one `scene_representation_summary` extension
  - all member tracks MUST be `scene_representation`, `auxiliary_visual`, or `timed_spatial_data`

This section identifies cross-track relationships. It does not redefine track timestamps, codec bitstream semantics, or fallback behavior.

The track relationships payload contains only the `group_count`, `reserved`, and exactly `group_count` relationship group records defined above. No trailing bytes are valid in `VMC/1.0`.

## Codec Registry

This RFC defines the following codec tokens:

- video: `h264`, `av1`, `hevc`, `vvc`
- audio: `aac`, `opus`, `flac`
- subtitle: `webvtt`, `srt`, `ass`, `pgs`

These are the registered codec tokens defined by RFC 0001.

Private-use codec identifiers are also valid in `VMC/1.0` if they begin with `x-`.

Writers that need to store a codec not yet registered by `VMC` MUST use a private-use identifier until a later RFC assigns a registered token.

Examples:

- `x-org.aomedia.av2`
- `x-com.example.experimental-codec`

### Mandatory Interoperability Baseline

General-purpose `VMC/1` readers SHOULD support this baseline set:

- `h264` video
- `aac` audio
- `avif` poster images
- `avif` trickplay images

Other registered codecs are valid `VMC/1` codec identifiers. Private-use codec identifiers are also valid. RFC 0001 defines the container placement and validation rules for both. Detailed carriage rules for codecs without dedicated sections in this document are outside the scope of RFC 0001.

`codec_id` class matching is mandatory:

- if `codec_id` is a registered token, it MUST belong to the class declared by `track_type`
- if `codec_id` is a private-use identifier, `track_type` is the authoritative media-class declaration

In `VMC/1.0`, `auxiliary_visual`, `timed_spatial_data`, and `scene_representation` tracks therefore always use private-use `codec_id` values until a later minor version registers standard tokens for those classes.

Private-use codec identifiers do not weaken the container rules:

- they still require a valid `track_type`
- they still require valid timing, indexing, and track-table structure
- they do not imply player support

### Subtitle Codec Policy

`VMC/1` explicitly includes these subtitle codecs because they cover the most common personal-media subtitle cases without dragging the container into every broadcast and captioning domain immediately:

- `webvtt`
  Modern text subtitle format and the cleanest structured text baseline.
- `srt`
  Extremely common in real-world media libraries and too common to ignore.
- `ass`
  Common in enthusiast and anime-oriented libraries and important for styled subtitle playback.
- `pgs`
  Common image-based subtitle format for Blu-ray style media.

This RFC includes these subtitle codecs in the registry because they are required for `FFmpeg` and `VLC` interoperability.

At the `VMC/1` structural level:

- subtitle tracks use the same track table, timing model, and sample/index model as other tracks
- subtitle tracks MAY carry codec-private bytes when their codec requires them
- subtitle sample payloads are not additionally compressed by the container in `VMC/1`
- `ass` subtitle tracks MAY reference font resources through the `resource_references` common track extension and the attachments section

RFC 0001 does not define a codec-specific carriage section for `webvtt`, `srt`, `ass`, or `pgs`. Those mappings are deferred from this document.

The following subtitle and caption families are outside RFC 0001:

- `dvbsub`
- `vobsub`
- `ttml` and `imsc`
- `cea-608`
- `cea-708`

They are not part of `VMC/1` as defined by RFC 0001.

### `h264` Carriage

For `codec_id = "h264"`:

- `codec_private` MUST contain a valid `AVCDecoderConfigurationRecord` (`avcC`)
- sample payloads MUST use length-prefixed NAL units, not Annex B start codes
- the NAL length size MUST be taken from `avcC`
- each sample payload MUST contain exactly one H.264 access unit
- `keyframe = 1` MUST only be set for IDR access units in `VMC/1`

Writers MAY ingest Annex B streams, but they MUST normalize them into the VMC length-prefixed form before serialization.

### `h264` Interoperability Profile

`h264` is the baseline video interoperability path for `VMC/1`.

This profile defines the required `h264` interoperability subset for `.vmc` demuxers and players, including upstream-oriented implementations such as `FFmpeg` and `VLC`, while excluding the full historical complexity of legacy H.264 deployment variants.

For the guaranteed portable `h264` path in `VMC/1`:

- video MUST be progressive, not interlaced
- bit depth MUST be 8-bit
- chroma format MUST be 4:2:0
- `avcC` carriage is REQUIRED
- Annex B storage on disk is NOT permitted
- DTS and PTS MUST both be present for every sample
- `keyframe = 1` MUST indicate an IDR access unit

This restriction applies only to the `VMC/1 h264 interoperability profile`. The broader `VMC/1` container model can still represent interlaced or mixed-scan video in track metadata.

The following are outside the guaranteed interoperability profile for `VMC/1`:

- interlaced H.264
- MVC
- SVC
- unusual chroma formats such as 4:2:2 and 4:4:4
- higher bit-depth variants such as 10-bit and 12-bit
- any on-disk representation that requires Annex B start-code parsing

RFC 0001 does not define an interoperability contract for non-profile H.264 in `.vmc`. Such files are outside the `VMC/1 h264 interoperability profile`.

Readers that implement only the guaranteed interoperability path MAY reject `h264` content outside this profile.

## Chapters Section

The chapters section is optional.

If present, it MUST use `compression = 1` (`zstd`).

The chapters section contains one linear chapter list in playback order. `VMC/1.0` does not define nested chapters, alternate chapter trees, or edition-specific chapter layouts.

### Chapters Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `chapter_count` | `u32` | Number of chapter records |
| 4 | 4 | `reserved` | `u32` | MUST be zero |
| 8 | variable | `chapters` | repeated | See chapter record |

Each chapter record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `chapter_id` | `u32` | Unique within the chapter section |
| 4 | 8 | `start_timestamp_ns` | `u64` | Chapter start |
| 12 | 2 | `chapter_kind` | `u16` | Registry below |
| 14 | 2 | `title_count` | `u16` | Number of localized title records |
| 16 | 4 | `reserved` | `u32` | MUST be zero |
| 20 | variable | `titles` | repeated | See chapter title record |

Each chapter title record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 3 | `language` | bytes | Canonical lowercase `ISO 639-3` |
| 3 | 1 | `reserved` | `u8` | MUST be zero |
| 4 | 4 | `title_length` | `u32` | Length of `title` |
| 8 | variable | `title` | bytes | UTF-8 chapter title |

`chapter_kind` values:

- `0 = unspecified`
- `1 = chapter`
- `2 = scene`
- `3 = opening`
- `4 = ending`
- `5 = recap`
- `6 = credits`
- `7 = preview`
- `8 = bonus`

Chapter records MUST be sorted by ascending `start_timestamp_ns`.

Within a chapter record, title records MUST be sorted by ascending `language`. A given `language` MUST NOT appear more than once within the same chapter.

Chapter end timestamps are implicit:

- for every chapter except the last chapter, the end timestamp is the next chapter's `start_timestamp_ns`
- for the last chapter, the end timestamp is the end of the media timeline

The chapters payload contains only the `chapter_count`, `reserved`, and exactly `chapter_count` chapter records defined above. No trailing bytes are valid in `VMC/1.0`.

## Supplemental Metadata Section

The supplemental metadata section is optional.

If present, it MUST use `compression = 1` (`zstd`).

The supplemental metadata section stores advisory JSON documents that extend file or track metadata without changing playback semantics. Structured metadata defined elsewhere in this RFC always takes precedence over conflicting supplemental metadata.

### Supplemental Metadata Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `document_count` | `u32` | Number of supplemental metadata documents |
| 4 | 4 | `reserved` | `u32` | MUST be zero |
| 8 | variable | `documents` | repeated | See supplemental metadata document record |

Each supplemental metadata document record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `scope_kind` | `u16` | Registry below |
| 2 | 2 | `version_major` | `u16` | Document schema major version |
| 4 | 2 | `version_minor` | `u16` | Document schema minor version |
| 6 | 2 | `reserved` | `u16` | MUST be zero |
| 8 | 4 | `scope_id` | `u32` | `0` for file scope, `track_id` for track scope |
| 12 | variable | `namespace` | length-prefixed ASCII | Registry below |
| variable | variable | `document_name` | length-prefixed ASCII | Lowercase identifier |
| variable | 4 | `json_length` | `u32` | Length of `json_payload` |
| variable | variable | `json_payload` | bytes | UTF-8 canonical JSON object |

`namespace` and `document_name` use `u32 length` followed by `length` bytes.

`scope_kind` values:

- `1 = file`
- `2 = track`

`namespace` and `document_name` MUST be lowercase ASCII and MUST match the pattern `[a-z0-9][a-z0-9.-]*`.

RFC 0001 defines no standard supplemental metadata namespaces.

Namespaces beginning with `vmc.` are reserved for future standard `VMC` specifications and are invalid in `VMC/1.0`.

Private-use namespaces MUST begin with `x-`.

In `VMC/1.0`, every supplemental metadata document therefore MUST use a private-use namespace.

`json_payload` MUST satisfy all of these rules:

- it MUST be UTF-8 without a BOM
- it MUST be a canonical JSON serialization as defined by RFC 8785
- its top-level value MUST be a JSON object

Supplemental metadata documents MUST be sorted by ascending `scope_kind`, then ascending `scope_id`, then ascending `namespace`, then ascending `document_name`.

A given `(scope_kind, scope_id, namespace, document_name)` tuple MUST NOT appear more than once.

The supplemental metadata payload contains only the `document_count`, `reserved`, and exactly `document_count` document records defined above. No trailing bytes are valid in `VMC/1.0`.

## Attachments Section

The attachments section is optional.

If present, it MUST use `compression = 1` (`zstd`).

The attachments section stores binary resources referenced by tracks. `VMC/1.0` defines this section for subtitle fonts, calibration payloads, and future spatial or scene resources.

### Attachments Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `attachment_count` | `u32` | Number of attachment records |
| 4 | 4 | `reserved` | `u32` | MUST be zero |
| 8 | variable | `attachments` | repeated | See attachment record |

Each attachment record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `resource_id` | `u32` | Unique within the attachments section |
| 4 | 2 | `resource_kind` | `u16` | Registry below |
| 6 | 2 | `reserved` | `u16` | MUST be zero |
| 8 | variable | `name` | length-prefixed UTF-8 | Required non-empty attachment name |
| variable | 4 | `payload_length` | `u32` | Length of `payload` |
| variable | variable | `payload` | bytes | Raw attachment payload |

`resource_kind` values:

- `1 = font-opentype`
- `2 = font-truetype`
- `3 = font-collection`
- `4 = calibration-binary`
- `5 = mesh-resource`
- `6 = point-cloud-resource`
- `7 = neural-model-resource`
- `8 = metadata-json`

Attachment records MUST be sorted by ascending `resource_id`.

The attachments payload contains only the `attachment_count`, `reserved`, and exactly `attachment_count` attachment records defined above. No trailing bytes are valid in `VMC/1.0`.

## Poster Section

The poster section is optional.

If present, it MUST use `compression = 0` (`none`), because the payload it carries is already AVIF-compressed.

The poster section contains exactly one poster image.

### Poster Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `image_format` | `u16` | MUST equal `1` (`avif`) |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | 4 | `width` | `u32` | Display width |
| 8 | 4 | `height` | `u32` | Display height |
| 12 | 4 | `payload_length` | `u32` | AVIF payload length |
| 16 | variable | `payload` | bytes | Complete AVIF payload |

The poster section payload contains only this single poster image record. No additional records or trailing bytes are valid in `VMC/1.0`.

## Media Sample Region

The media sample region is an ordered sequence of sample blocks.

The media sample region contains only serialized `VSMP` sample blocks. Padding bytes, alignment bytes, and out-of-band side-data blocks are not valid in `VMC/1.0`.

Each sample block has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 4 | `magic` | bytes | MUST equal `VSMP` |
| 4 | 4 | `track_id` | `u32` | References track table |
| 8 | 8 | `decode_timestamp_ns` | `u64` | DTS |
| 16 | 8 | `presentation_timestamp_ns` | `u64` | PTS |
| 24 | 8 | `duration_ns` | `u64` | Sample duration |
| 32 | 2 | `flags` | `u16` | See below |
| 34 | 2 | `reserved` | `u16` | MUST be zero |
| 36 | 8 | `payload_length` | `u64` | Payload length |
| 44 | variable | `payload` | bytes | Codec packet data |

Sample flag bits:

- bit 0: `keyframe`
- bit 1: `discontinuity`
- bit 2: `codec_config`

All other bits MUST be zero.

Sample blocks MUST be serialized in canonical order:

1. `decode_timestamp_ns`
2. `track_id`
3. `presentation_timestamp_ns`

Each sample block begins immediately after the previous sample block ends.

The minimum serialized `decode_timestamp_ns` value in the file MUST be `0`.

## Trickplay Section

The trickplay section is optional.

If present, it MUST use `compression = 0` (`none`), because the payloads it carries are already AVIF-compressed.

### Trickplay Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `image_format` | `u16` | `1 = avif` |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | 4 | `image_count` | `u32` | Number of images |
| 8 | variable | `images` | repeated | See image record |

Each trickplay image record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 8 | `timestamp_ns` | `u64` | Timeline target |
| 8 | 4 | `width` | `u32` | Display width |
| 12 | 4 | `height` | `u32` | Display height |
| 16 | 4 | `payload_length` | `u32` | AVIF payload length |
| 20 | variable | `payload` | bytes | Complete AVIF payload |

Trickplay image timestamps MUST be strictly increasing.

The trickplay section payload contains only the `image_format`, `image_count`, and serialized image records defined above. No additional records or trailing bytes are valid in `VMC/1.0`.

## Index Section

The index section MUST use `compression = 1` (`zstd`).

### Index Payload

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 8 | `sample_count` | `u64` | Number of index entries |
| 8 | variable | `entries` | repeated | One per media sample |
| variable | 2 | `parameter_count` | `u16` | Number of index parameters |
| variable | 2 | `reserved` | `u16` | MUST be zero |
| variable | variable | `parameters` | repeated | Optional playback-oriented parameters |

Each sample index entry has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 8 | `sample_offset` | `u64` | Offset of `VSMP` block |
| 8 | 4 | `track_id` | `u32` | Track id |
| 12 | 2 | `flags` | `u16` | Same as sample flags |
| 14 | 2 | `reserved` | `u16` | MUST be zero |
| 16 | 8 | `decode_timestamp_ns` | `u64` | DTS |
| 24 | 8 | `presentation_timestamp_ns` | `u64` | PTS |
| 32 | 8 | `duration_ns` | `u64` | Duration |
| 40 | 8 | `payload_length` | `u64` | Payload length |

Each index parameter record has this layout:

| Offset | Size | Field | Type | Notes |
|---|---:|---|---|---|
| 0 | 2 | `parameter_id` | `u16` | Registry below |
| 2 | 2 | `reserved` | `u16` | MUST be zero |
| 4 | 4 | `value_length` | `u32` | Length of parameter value |
| 8 | variable | `value` | bytes | Parameter payload |

Defined index parameters:

| Parameter ID | Name | Value Layout | Notes |
|---:|---|---|---|
| `0x0001` | `intro_range` | `start_timestamp_ns: u64`, `end_timestamp_ns: u64` | Optional intro-skip range |

The index payload contains only the `sample_count` field, exactly `sample_count` sample index entries, the `parameter_count` field, and exactly `parameter_count` parameter records.

Index parameter ids outside this registry are not valid in `VMC/1.0`.

## Validation Rules

Writers and strict readers MUST enforce these rules:

- there MUST be at least one track
- `track_id` values MUST be unique
- all sample `track_id` values MUST reference a defined track
- section order MUST match this RFC
- top-level regions MUST be contiguous and MUST NOT overlap
- no bytes may appear before the header, between top-level regions, or after the footer
- metadata and track table sections MUST be present
- the track relationships section, when present, MUST be present exactly once
- the chapters section, when present, MUST be present exactly once
- the supplemental metadata section, when present, MUST be present exactly once
- the attachments section, when present, MUST be present exactly once
- the poster section, when present, MUST be present exactly once
- the metadata, track table, track relationships, chapters, supplemental metadata, attachments, poster, trickplay, and index section headers MUST use the section magic and compression values defined by this RFC
- index section MUST be present
- footer values for `sample_count`, `index_offset`, and `index_length` MUST match the header
- footer `digest_algorithm_id` MUST be one of the values defined by this RFC
- footer `digest_length` MUST be less than or equal to `64`
- in `VMC/1.0`, footer `digest_algorithm_id` MUST equal `1` (`sha-256`)
- in `VMC/1.0`, footer `digest_length` MUST equal `32`
- bytes in `file_digest` beyond `digest_length` MUST be zero
- the footer MUST begin at `index_offset + index_length`
- `sample_count` MUST be greater than zero
- `sample_data_length` MUST be greater than zero
- sample blocks MUST be in canonical order
- the minimum serialized `decode_timestamp_ns` value in the file MUST be `0`
- index entries MUST be in canonical order
- sample count in the header, footer, and index MUST agree
- `language` fields MUST be canonical `ISO 639-3`
- metadata timestamps MUST be canonical UTC `ISO 8601-1:2019`
- empty optional text fields are invalid
- unknown metadata field ids are invalid
- unknown index parameter ids are invalid
- if `track_relationships_offset` is zero, `track_relationships_length` MUST be zero
- if `track_relationships_offset` is non-zero, `track_relationships_length` MUST be non-zero
- if `chapters_offset` is zero, `chapters_length` MUST be zero
- if `chapters_offset` is non-zero, `chapters_length` MUST be non-zero
- if `supplemental_metadata_offset` is zero, `supplemental_metadata_length` MUST be zero
- if `supplemental_metadata_offset` is non-zero, `supplemental_metadata_length` MUST be non-zero
- if `attachments_offset` is zero, `attachments_length` MUST be zero
- if `attachments_offset` is non-zero, `attachments_length` MUST be non-zero
- `sample_data_offset + sample_data_length` MUST equal `trickplay_offset` when the trickplay section is present, otherwise `index_offset`
- relationship group records MUST be sorted by ascending `group_id`
- duplicate relationship `group_id` values are invalid
- relationship `group_kind` values outside the defined set are invalid
- relationship group `member_count` MUST be greater than zero
- within a relationship group, member records MUST be sorted by ascending `track_id`
- within a relationship group, duplicate member `track_id` values are invalid
- within a relationship group, group extension records MUST be sorted by ascending `extension_id`
- within a relationship group, duplicate group extension `extension_id` values are invalid
- unknown standard relationship group extension `extension_id` values in the range `0x0001` through `0x7FFF` are invalid in `VMC/1.0`
- every relationship member `track_id` MUST reference a defined track
- relationship member `member_role` values outside the defined set are invalid
- relationship member `dependency_flags` bits outside the defined set are invalid
- if relationship group `primary_track_id` is non-zero, it MUST reference a member of the same relationship group
- if relationship group `group_kind` is `stereo_pair`, it MUST contain exactly `2` members, exactly one `left_view` member, exactly one `right_view` member, and all member tracks MUST be `video`
- if relationship group `group_kind` is `stereo_pair`, it MUST carry exactly one `presentation_model_summary` extension with `presentation_class = stereo`
- if relationship group `group_kind` is `multiview_set`, it MUST contain at least `1` member and all member tracks MUST be `video`
- if relationship group `group_kind` is `multiview_set`, it MUST carry exactly one `presentation_model_summary` extension whose `presentation_class` is `multiview`, `three_dof`, or `three_dof_plus`
- if relationship group `group_kind` is `texture_depth_set`, it MUST contain at least `2` members, at least one member with role `depth`, at least one member with role `texture` or `primary`, and all member tracks MUST be `video` or `auxiliary_visual`
- if relationship group `group_kind` is `base_enhancement_set`, it MUST contain at least `2` members, exactly one member with role `base_layer`, at least one member with role `enhancement_layer`, and all member tracks MUST be `video`, `auxiliary_visual`, or `scene_representation`
- if relationship group `group_kind` is `auxiliary_visual_set`, it MUST contain at least `2` members, exactly one member with role `primary`, at least one member with role `auxiliary`, `alpha`, `mask`, or `depth`, and all member tracks MUST be `video`, `auxiliary_visual`, or `scene_representation`
- if relationship group `group_kind` is `operating_point_set`, it MUST contain at least `1` member and all member tracks MUST be `video`, `auxiliary_visual`, or `scene_representation`
- if relationship group `group_kind` is `projected_media_set`, it MUST contain at least `1` member, MUST carry exactly one `presentation_model_summary` extension, MUST carry exactly one `projection_summary` extension, and all member tracks MUST be `video`, `auxiliary_visual`, or `timed_spatial_data`
- if relationship group `group_kind` is `scene_media_set`, it MUST contain at least `1` member with role `scene`, MUST carry exactly one `presentation_model_summary` extension whose `presentation_class` is `volumetric` or `six_dof_limited`, MUST carry exactly one `scene_representation_summary` extension, and all member tracks MUST be `scene_representation`, `auxiliary_visual`, or `timed_spatial_data`
- if a `presentation_model_summary` extension is present, `presentation_class` MUST be one of the values defined by this RFC, `view_count` MUST be greater than zero, and `default_view_count` MUST be greater than zero
- if a `presentation_model_summary` extension is present, `default_view_count` MUST be less than or equal to `view_count`
- if a `presentation_model_summary` extension is present and `default_primary_view_index` is not `0xFFFF`, `default_primary_view_index` MUST be less than `view_count`
- if a `presentation_model_summary` extension is present, `flags` bits outside the defined set are invalid
- if a `projection_summary` extension is present, `projection_kind` MUST be one of the values defined by this RFC
- if a `stereo_geometry_summary` extension is present, `eye_order` MUST be one of the values defined by this RFC
- if an `operating_point_summary` extension is present, `operating_point_count` MUST be greater than zero
- if a `scene_representation_summary` extension is present, `scene_kind` and `spatial_dimension_class` MUST be one of the values defined by this RFC
- external reference records MUST be sorted by ascending `system`, then ascending `entity_kind`
- duplicate `(system, entity_kind)` external reference pairs are invalid
- external reference `entity_kind` values outside the defined set are invalid
- external reference `system` values that are neither standard systems nor private-use `x-...` systems are invalid
- standard external reference `value` fields MUST match the syntax defined by this RFC for their `system`
- chapter records MUST be sorted by ascending `start_timestamp_ns`
- duplicate chapter `chapter_id` values are invalid
- chapter `chapter_kind` values outside the defined set are invalid
- chapter `start_timestamp_ns` values MUST be strictly increasing
- chapter `start_timestamp_ns` values, when present, MUST fit within the media timeline
- chapter title `language` values MUST be canonical `ISO 639-3`
- chapter title records within a chapter MUST be sorted by ascending `language`
- duplicate chapter title `language` values within a chapter are invalid
- chapter title strings MUST be valid UTF-8 and MUST be non-empty
- supplemental metadata documents MUST be sorted by ascending `scope_kind`, then ascending `scope_id`, then ascending `namespace`, then ascending `document_name`
- duplicate `(scope_kind, scope_id, namespace, document_name)` supplemental metadata tuples are invalid
- supplemental metadata `scope_kind` values outside the defined set are invalid
- if supplemental metadata `scope_kind` is `file`, `scope_id` MUST be zero
- if supplemental metadata `scope_kind` is `track`, `scope_id` MUST reference a defined track
- supplemental metadata `namespace` and `document_name` values MUST match the syntax defined by this RFC
- supplemental metadata namespaces beginning with `vmc.` are invalid in `VMC/1.0`
- supplemental metadata namespaces that do not begin with `x-` are invalid in `VMC/1.0`
- supplemental metadata JSON payloads MUST be canonical RFC 8785 JSON objects
- attachment records MUST be sorted by ascending `resource_id`
- duplicate attachment `resource_id` values are invalid
- attachment `resource_kind` values outside the defined set are invalid
- attachment `name` values MUST be valid UTF-8 and MUST be non-empty
- `track_type` values outside the defined set are invalid
- `codec_id` values that are neither registered tokens nor private-use identifiers are invalid
- registered `codec_id` values that do not match the declared `track_type` class are invalid
- `flags` bits outside the defined set are invalid
- if `flags` bit `1` (`forced`) is set, `track_type` MUST equal `subtitle`
- if `flags` bit `2` (`hearing_impaired`) is set, `track_type` MUST equal `audio` or `subtitle`
- if `flags` bit `3` (`visual_impaired`) is set, `track_type` MUST equal `audio`
- if `flags` bit `4` (`commentary`) is set, `track_type` MUST equal `audio` or `subtitle`
- if `flags` bit `5` (`lyrics`) is set, `track_type` MUST equal `subtitle`
- if `flags` bit `6` (`karaoke`) is set, `track_type` MUST equal `subtitle`
- if `flags` bit `7` (`original`) is set, `track_type` MUST equal `audio`
- if `flags` bit `8` (`dub`) is set, `track_type` MUST equal `audio`
- `flags` bit `7` (`original`) and bit `8` (`dub`) MUST NOT both be set on the same track
- `track_duration_ns` MUST be greater than zero
- `track_extension_count` MUST match the number of serialized common track extension records
- common track extension records MUST be sorted by ascending `extension_id`
- duplicate common track `extension_id` values are invalid
- unknown standard common track `extension_id` values in the range `0x0001` through `0x7FFF` are invalid in `VMC/1.0`
- if a `codec_profile_level_summary` extension is present, `profile` MUST be non-empty
- if a `display_transform_summary` extension is present, `track_type` MUST equal `video`
- if an `audio_channel_map` extension is present, `track_type` MUST equal `audio`
- if a `resource_references` extension is present, the attachments section MUST be present
- if a `view_identity_summary` extension is present, `track_type` MUST equal `video`, `auxiliary_visual`, or `scene_representation`
- if a `packed_layout_summary` extension is present, `track_type` MUST equal `video`
- if a `camera_calibration_summary` extension is present, `track_type` MUST equal `video`, `auxiliary_visual`, or `timed_spatial_data`
- if a `depth_model_summary` extension is present, `track_type` MUST equal `video` or `auxiliary_visual`
- if an `alpha_mask_summary` extension is present, `track_type` MUST equal `video` or `auxiliary_visual`
- if a `multiview_track_summary` extension is present, `track_type` MUST equal `video`
- `resource_references` `resource_id` values MUST be sorted ascending
- duplicate `resource_references` `resource_id` values are invalid
- every `resource_references` `resource_id` MUST reference an attachment in the attachments section
- video `width` and `height` MUST be non-zero
- video `pixel_aspect_ratio_num` and `pixel_aspect_ratio_den` MUST be non-zero
- video `frame_rate_num` and `frame_rate_den` MUST either both be zero or both be non-zero
- video `scan_type` MUST be one of the values defined by this RFC
- video `field_order` MUST be one of the values defined by this RFC
- if video `scan_type` is `progressive`, video `field_order` MUST equal `progressive-or-none`
- if video `scan_type` is `interlaced`, video `field_order` MUST equal `top-field-first` or `bottom-field-first`
- if video `scan_type` is `mixed`, video `field_order` MUST equal `mixed`
- if video `field_order` is `progressive-or-none`, video `scan_type` MUST equal `progressive`
- if video `field_order` is `top-field-first` or `bottom-field-first`, video `scan_type` MUST equal `interlaced`
- if video `field_order` is `mixed`, video `scan_type` MUST equal `mixed`
- video `bits_per_channel` MUST be non-zero
- video `color_range` MUST be one of the values defined by this RFC
- video `chroma_siting_horz` and `chroma_siting_vert` MUST be one of the values defined by this RFC
- video `bitrate_window_ms` MUST be `0` or `1000`
- if video `bitrate_window_ms` is `0`, `bitrate_avg_bps`, `bitrate_min_bps`, and `bitrate_max_bps` MUST all be zero
- if video `bitrate_window_ms` is `1000`, `bitrate_avg_bps`, `bitrate_min_bps`, and `bitrate_max_bps` MUST all be greater than zero
- if video `bitrate_window_ms` is `1000`, `bitrate_min_bps` MUST be less than or equal to `bitrate_avg_bps`
- if video `bitrate_window_ms` is `1000`, `bitrate_avg_bps` MUST be less than or equal to `bitrate_max_bps`
- video extension records MUST be sorted by ascending `extension_id`
- duplicate video `extension_id` values are invalid
- unknown standard video `extension_id` values in the range `0x0001` through `0x7FFF` are invalid in `VMC/1.0`
- if `video_signal_flags` bit `0` is clear, all mastering display fields MUST be zero
- if `video_signal_flags` bit `0` is set, `max_luminance_cd_m2` MUST be greater than zero and `min_luminance_cd_m2` MUST be greater than or equal to zero
- if `video_signal_flags` bit `0` is set, `primary_r_x`, `primary_r_y`, `primary_g_x`, `primary_g_y`, `primary_b_x`, `primary_b_y`, `white_point_x`, and `white_point_y` MUST each be in the inclusive range `0.0` to `1.0`
- if `video_signal_flags` bit `1` is clear, `max_cll_cd_m2` and `max_fall_cd_m2` MUST both be zero
- if `video_signal_flags` bit `1` is set, `max_cll_cd_m2` and `max_fall_cd_m2` MUST both be greater than zero
- if `video_signal_flags` bit `3` is clear, no `dolby_vision_summary` extension may be present
- if `video_signal_flags` bit `3` is set, exactly one `dolby_vision_summary` extension MUST be present
- if a `dolby_vision_summary` extension is present, its `profile_id` and `level_id` MUST both be greater than zero
- if a `dolby_vision_summary` extension is present, any non-zero `base_layer_track_id` or `enhancement_layer_track_id` value MUST reference another `video` track in the same file
- if a `display_transform_summary` extension is present, `rotation_degrees_cw` MUST equal `0`, `90`, `180`, or `270`
- if a `display_transform_summary` extension is present, `horizontal_mirror` and `vertical_mirror` MUST each equal `0` or `1`
- if a `view_identity_summary` extension is present, `semantic_role` MUST be one of the values defined by this RFC
- if a `view_identity_summary` extension is present, `flags` bits outside the defined set are invalid
- if a `packed_layout_summary` extension is present, `packing_mode` MUST be one of the values defined by this RFC
- if a `packed_layout_summary` extension is present, `eye_order` MUST be one of the values defined by this RFC
- if a `camera_calibration_summary` extension is present, `calibration_kind` and `reference_space` MUST be one of the values defined by this RFC
- if a `depth_model_summary` extension is present, `depth_kind` and `units_kind` MUST be one of the values defined by this RFC
- if an `alpha_mask_summary` extension is present, `alpha_kind` MUST be one of the values defined by this RFC
- if an `alpha_mask_summary` extension is present, `flags` bits outside the defined set are invalid
- if a `multiview_track_summary` extension is present, `view_count` MUST be greater than zero
- if a `multiview_track_summary` extension is present and `default_view_index` is not `0xFFFF`, `default_view_index` MUST be less than `view_count`
- if a `multiview_track_summary` extension is present, `stereo_mode` MUST be one of the values defined by this RFC
- audio `sample_rate_hz` MUST be greater than zero
- audio `channel_count` MUST be greater than zero
- audio `speaker_mask` bits outside the defined set MUST be zero
- if audio `speaker_mask` is non-zero, the number of set bits MUST equal `channel_count`
- audio `bitrate_window_ms` MUST be `0` or `1000`
- if audio `bitrate_window_ms` is `0`, `bitrate_avg_bps`, `bitrate_min_bps`, and `bitrate_max_bps` MUST all be zero
- if audio `bitrate_window_ms` is `1000`, `bitrate_avg_bps`, `bitrate_min_bps`, and `bitrate_max_bps` MUST all be greater than zero
- if audio `bitrate_window_ms` is `1000`, `bitrate_min_bps` MUST be less than or equal to `bitrate_avg_bps`
- if audio `bitrate_window_ms` is `1000`, `bitrate_avg_bps` MUST be less than or equal to `bitrate_max_bps`
- if an `audio_channel_map` extension is present, its `channel_count` MUST equal audio `channel_count`
- if an `audio_channel_map` extension is present, every `channel_label` MUST be one of the values defined by this RFC
- if an `audio_channel_map` extension is present, duplicate `channel_label` values are invalid
- if audio `speaker_mask` is non-zero and an `audio_channel_map` extension is present, the set of `channel_label` values MUST equal the set of positions declared by `speaker_mask`
- subtitle `type_specific` reserved bytes MUST all be zero
- auxiliary visual `auxiliary_kind` and `sample_model` MUST be one of the values defined by this RFC
- if auxiliary visual `sample_model` is `raster` or `atlas`, `width` and `height` MUST both be greater than zero
- timed spatial data `data_kind` and `scope_kind` MUST be one of the values defined by this RFC
- scene representation `scene_kind` and `spatial_dimension_class` MUST be one of the values defined by this RFC
- if `poster_offset` is zero, `poster_length` MUST be zero
- if `poster_offset` is non-zero, `poster_length` MUST be non-zero
- `intro_range`, when present, MUST satisfy `start < end`
- `intro_range`, when present, MUST fit within the media timeline
- poster image dimensions MUST be non-zero
- poster AVIF payloads MUST identify as `avif` or `avis`
- trickplay timestamps, when present, MUST fit within the media timeline
- trickplay image dimensions MUST be non-zero
- AVIF trickplay payloads MUST identify as `avif` or `avis`

## Versioning

`VMC/1` uses a `major.minor` file version in the header.

- a higher `major` version is incompatible and MUST be rejected
- a higher `minor` version extends `VMC/1` within the same major format family
- a higher `minor` version may add track types, registered codec tokens, common track extension ids, relationship group extension ids, video signal extension ids, new versions of existing extensions, metadata field ids, index parameter ids, attachment resource kinds, digest algorithm ids, relationship group kinds, and relationship member roles
- a reader MUST reject any file whose `minor` version is higher than the highest `minor` version that reader implements

## Deferred Specifications

The following items are not part of RFC 0001 and require separate specification work:

1. detailed carriage rules for `av1`, `hevc`, `vvc`, `opus`, `flac`, `webvtt`, and `pgs`
2. detailed carriage rules for `aac`, `srt`, and `ass`
3. detailed carriage rules and interoperable profiles for private-use `auxiliary_visual`, `timed_spatial_data`, and `scene_representation` codecs
4. interoperable mappings for multiview, packed stereo, projection, calibration, and immersive-scene media beyond the structural rules in RFC 0001
5. a portable interoperability profile layered on top of `VMC/1`
6. stronger integrity options, including per-section or per-segment hashing
7. any streaming-oriented sibling profile
