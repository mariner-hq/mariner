import { strings } from "@/lib/strings";
import { payloadValue, valueString } from "@/pages/admin/settings/setting-values";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

export interface SimpleSettingDef {
  key: string;
  /** Plain-language row label — never the dotted registry key. */
  label: string;
  /** One-line plain-language explanation shown in a hover tooltip next to
   *  the label (same treatment as the advanced view's field hints). */
  description: string;
  /** Control + value semantics: `toggle` = bool switch; `number` = numeric
   *  input; `text` = free text; `days` = numeric input in whole days (the raw
   *  value is seconds or hours and converts via `daysFactor`). */
  kind: "toggle" | "number" | "text" | "days";
  /** Raw-value → days divisor when `kind === "days"` (ttl: seconds, session
   *  expiry: hours, retention: already days). */
  daysFactor?: number;
}

export interface SimpleSection {
  title: string;
  settings: SimpleSettingDef[];
}

/** The simple-mode sections — a curated, plain-language subset of the
 *  editable registry (crates/core/config.rs `EDITABLE_SETTINGS`). Rows map
 *  1:1 to setting keys; a key missing from the snapshot is skipped. */
export const SIMPLE_SECTIONS: SimpleSection[] = [
  {
    title: strings.settings.simple.server,
    settings: [
      {
        key: "server.name",
        label: strings.settings.simple.serverName,
        description: strings.settings.simple.serverNameDesc,
        kind: "text",
      },
    ],
  },
  {
    title: strings.settings.simple.movies,
    settings: [
      {
        key: "trickplay.enabled",
        label: strings.settings.simple.trickplay,
        description: strings.settings.simple.trickplayDesc,
        kind: "toggle",
      },
      {
        key: "enrichment.probe_enabled",
        label: strings.settings.simple.probe,
        description: strings.settings.simple.probeDesc,
        kind: "toggle",
      },
    ],
  },
  {
    title: strings.settings.simple.playback,
    settings: [
      {
        key: "hls.max_concurrent_sessions",
        label: strings.settings.simple.maxSessions,
        description: strings.settings.simple.maxSessionsDesc,
        kind: "number",
      },
      {
        key: "hardware.encoding.enabled",
        label: strings.settings.simple.hardwareEncode,
        description: strings.settings.simple.hardwareEncodeDesc,
        kind: "toggle",
      },
      {
        key: "hardware.decoding.enabled",
        label: strings.settings.simple.hardwareDecode,
        description: strings.settings.simple.hardwareDecodeDesc,
        kind: "toggle",
      },
      {
        key: "hls.full_gpu_ladder",
        label: strings.settings.simple.fullGpu,
        description: strings.settings.simple.fullGpuDesc,
        kind: "toggle",
      },
      {
        key: "hls.output_video_codec",
        label: strings.settings.simple.outputCodec,
        description: strings.settings.simple.outputCodecDesc,
        kind: "text",
      },
      {
        key: "hls.audio_passthrough_codecs",
        label: strings.settings.simple.audioPassthrough,
        description: strings.settings.simple.audioPassthroughDesc,
        kind: "text",
      },
    ],
  },
  {
    title: strings.settings.simple.storage,
    settings: [
      {
        key: "downloads.ttl_seconds",
        label: strings.settings.simple.downloadTtl,
        description: strings.settings.simple.downloadTtlDesc,
        kind: "days",
        daysFactor: 86_400,
      },
      {
        key: "auth.session_expiry_hours",
        label: strings.settings.simple.sessionExpiry,
        description: strings.settings.simple.sessionExpiryDesc,
        kind: "days",
        daysFactor: 24,
      },
      {
        key: "activity_feed.retention_days",
        label: strings.settings.simple.activityRetention,
        description: strings.settings.simple.activityRetentionDesc,
        kind: "days",
        daysFactor: 1,
      },
    ],
  },
];

/** The value as shown in the simple page — `days` defs round the raw value
 *  to whole days, everything else is the plain value string. */
export function simpleDisplayValue(def: SimpleSettingDef, value: unknown): string {
  if (def.kind === "days") {
    const raw = typeof value === "number" ? value : Number(valueString(value));
    return Number.isFinite(raw) ? String(Math.round(raw / (def.daysFactor ?? 1))) : "";
  }
  return valueString(value);
}

/** The payload sent to `PUT /settings/{key}` — `days` defs convert back to
 *  the raw unit; everything else reuses the shared kind-based conversion. */
export function simplePayloadValue(def: SimpleSettingDef, setting: SettingValueResponse, draft: unknown): unknown {
  if (def.kind === "days") return Number(valueString(draft)) * (def.daysFactor ?? 1);
  return payloadValue(setting.kind, draft);
}
