import { strings } from "@/lib/strings";

/** Human labels for the editable registry keys (crates/core/config.rs
 *  `EDITABLE_SETTINGS`) — every registry key has one; unknown keys fall back
 *  to the dotted key itself. */
export const SETTING_LABELS: Record<string, string> = {
  "server.name": strings.settings.serverName,
  "oidc.auto_provision": strings.settings.settings.autoProvision,
  "auth.session_expiry_hours": strings.settings.settings.sessionExpiry,
  "log_level": strings.settings.logLevel,
  "logging.format": strings.settings.settings.logFormat,
  "activity_feed.retention_days": strings.settings.settings.activityRetention,
  "activity_feed.max_rows": strings.settings.settings.activityMaxRows,
  "downloads.ttl_seconds": strings.settings.settings.downloadTtl,
  "images.enabled": strings.settings.settings.imagesEnabled,
  "images.prefetch": strings.settings.settings.imagesPrefetch,
  "images.max_concurrent_downloads": strings.settings.settings.imagesMaxConcurrent,
  "images.max_cache_mb": strings.settings.settings.imagesMaxCacheMb,
  "trickplay.enabled": strings.settings.settings.trickplayEnabled,
  "trickplay.jpeg_quality": strings.settings.settings.trickplayQuality,
  "trickplay.max_concurrent": strings.settings.settings.trickplayMaxConcurrent,
  "trickplay.interval_seconds": strings.settings.settings.trickplayInterval,
  "trickplay.thumb_width": strings.settings.settings.trickplayThumbWidth,
  "trickplay.thumb_height": strings.settings.settings.trickplayThumbHeight,
  "trickplay.tile_columns": strings.settings.settings.trickplayTileColumns,
  "trickplay.ffmpeg_threads": strings.settings.settings.trickplayFfmpegThreads,
  "trickplay.filter_threads": strings.settings.settings.trickplayFilterThreads,
  "hls.segment_ttl_seconds": strings.settings.settings.hlsTtl,
  "hls.max_concurrent_sessions": strings.settings.settings.hlsMaxConcurrentSessions,
  "hls.audio_passthrough_codecs": strings.settings.settings.hlsAudioPassthrough,
  "hls.output_video_codec": strings.settings.settings.hlsOutputCodec,
  "enrichment.metadata_language": strings.settings.settings.metadataLanguage,
  "enrichment.probe_enabled": strings.settings.settings.probeEnabled,
  "enrichment.max_concurrent": strings.settings.settings.enrichmentMaxConcurrent,
  "enrichment.per_item_timeout_seconds": strings.settings.settings.enrichmentPerItemTimeout,
  "enrichment.probe_max_concurrent": strings.settings.settings.enrichmentProbeMaxConcurrent,
  "enrichment.probe_timeout_seconds": strings.settings.settings.enrichmentProbeTimeout,
  "hardware.encoding.enabled": strings.settings.settings.hardwareEncoding,
  "hardware.encoding.device": strings.settings.settings.hardwareEncodeDriver,
  "hardware.decoding.enabled": strings.settings.settings.hardwareDecoding,
  "hardware.decoding.device": strings.settings.settings.hardwareDecodeDriver,
};

/** The human label for an editable setting key (search + field headings). */
export function settingLabel(key: string): string {
  return key in SETTING_LABELS ? SETTING_LABELS[key] : key;
}

/** Per-key hint copy — only registry keys with one appear here. */
export const SETTING_HINTS: Record<string, string> = {
  "oidc.auto_provision": strings.settings.settings.autoProvisionHint,
  "auth.session_expiry_hours": strings.settings.settings.sessionExpiryHint,
  "log_level": strings.settings.settings.logLevelHint,
  "logging.format": strings.settings.settings.logFormatHint,
  "activity_feed.retention_days": strings.settings.settings.activityHint,
  "activity_feed.max_rows": strings.settings.settings.activityHint,
  "downloads.ttl_seconds": strings.settings.settings.downloadTtlHint,
  "images.enabled": strings.settings.settings.imagesEnabledHint,
  "images.prefetch": strings.settings.settings.imagesPrefetchHint,
  "images.max_concurrent_downloads": strings.settings.settings.imagesMaxConcurrentHint,
  "images.max_cache_mb": strings.settings.settings.imagesMaxCacheMbHint,
  "trickplay.jpeg_quality": strings.settings.settings.trickplayQualityHint,
  "trickplay.max_concurrent": strings.settings.settings.trickplayConcurrentHint,
  "trickplay.interval_seconds": strings.settings.settings.trickplayGeometryHint,
  "trickplay.thumb_width": strings.settings.settings.trickplayGeometryHint,
  "trickplay.thumb_height": strings.settings.settings.trickplayGeometryHint,
  "trickplay.tile_columns": strings.settings.settings.trickplayGeometryHint,
  "trickplay.ffmpeg_threads": strings.settings.settings.trickplayThreadsHint,
  "trickplay.filter_threads": strings.settings.settings.trickplayThreadsHint,
  "hls.segment_ttl_seconds": strings.settings.settings.hlsTtlHint,
  "hls.max_concurrent_sessions": strings.settings.settings.hlsMaxConcurrentSessionsHint,
  "hls.audio_passthrough_codecs": strings.settings.settings.hlsAudioPassthroughHint,
  "hls.output_video_codec": strings.settings.settings.hlsOutputCodecHint,
  "enrichment.metadata_language": strings.settings.settings.metadataLanguageHint,
  "enrichment.probe_enabled": strings.settings.settings.probeHint,
  "enrichment.max_concurrent": strings.settings.settings.enrichmentMaxConcurrentHint,
  "enrichment.per_item_timeout_seconds": strings.settings.settings.enrichmentPerItemTimeoutHint,
  "enrichment.probe_max_concurrent": strings.settings.settings.enrichmentProbeMaxConcurrentHint,
  "enrichment.probe_timeout_seconds": strings.settings.settings.enrichmentProbeTimeoutHint,
  "hardware.encoding.enabled": strings.settings.settings.hardwareEncodingHint,
  "hardware.encoding.device": strings.settings.settings.hardwareDriverHint,
  "hardware.decoding.enabled": strings.settings.settings.hardwareDecodingHint,
  "hardware.decoding.device": strings.settings.settings.hardwareDriverHint,
};

/** Provenance label for the `source` field ("default" | "file" | "env" | "db"). */
export const SOURCE_LABELS: Record<string, string> = {
  default: strings.settings.settings.sourceDefault,
  file: strings.settings.settings.sourceFile,
  env: strings.settings.settings.sourceEnv,
  db: strings.settings.settings.sourceDb,
};
