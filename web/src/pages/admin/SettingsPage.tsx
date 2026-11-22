import { useMemo, useState } from "react";
import { Activity, Cpu, Download, FileOutput, Gauge, Image as ImageIcon, KeyRound, Languages, ListChecks, Play, Radio, Server, SkipForward, Sparkles, Terminal, Timer, Zap } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Input } from "@/components/ui/Input";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useSettings } from "@/hooks/use-settings";
import { strings } from "@/lib/strings";
import { EndSessionsButton } from "@/pages/admin/settings/EndSessionsButton";
import { OidcPanel } from "@/pages/admin/settings/OidcPanel";
import { ServerDetails } from "@/pages/admin/settings/ServerDetails";
import { SettingsModeToggle } from "@/pages/admin/settings/SettingsModeToggle";
import { settingLabel } from "@/pages/admin/settings/settings-labels";
import { SettingsCard } from "@/pages/admin/settings/SettingsCard";
import { parseHardwareDevices, type HardwareDevice } from "@/pages/admin/settings/hardware-devices";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];
type ReadOnlySettingResponse = components["schemas"]["ReadOnlySettingResponse"];

/** Stable empty snapshots — `data?.editable ?? …` must not mint a new array
 *  per render or the card-filter useMemo churns. */
const NO_EDITABLE: SettingValueResponse[] = [];
const NO_READ_ONLY: ReadOnlySettingResponse[] = [];

/** Which editable keys each settings card owns — the cards mirror the
 *  general-settings screen export (Server / Session / Sign-in / Logging). */
const SERVER_CARD_KEYS = ["server.name"];
const SIGNIN_CARD_KEYS = ["oidc.auto_provision"];
const SESSION_CARD_KEYS = ["auth.session_expiry_hours"];
const LOGGING_CARD_KEYS = ["log_level", "logging.format"];
const DOWNLOADS_CARD_KEYS = [
  "downloads.ttl_seconds",
  "downloads.max_concurrent",
  "downloads.threads",
  "downloads.max_bytes_per_user",
  "downloads.min_free_bytes",
  "downloads.max_cache_bytes",
];
const QUEUE_CARD_KEYS = ["jobs.max_concurrent"];
const IMAGES_CARD_KEYS = [
  "images.enabled",
  "images.prefetch",
  "images.max_concurrent_downloads",
  "images.max_cache_mb",
];
const PLAYBACK_CARD_KEYS = [
  "trickplay.enabled",
  "trickplay.jpeg_quality",
  "trickplay.max_concurrent",
  "trickplay.interval_seconds",
  "trickplay.thumb_width",
  "trickplay.thumb_height",
  "trickplay.tile_columns",
  "trickplay.ffmpeg_threads",
  "trickplay.filter_threads",
  "trickplay.hwaccel_time_budget_secs",
  "trickplay.hwaccel_recovery_grace_secs",
];
const MARKERS_CARD_KEYS = [
  "markers.enabled",
  "markers.auto_detect",
  "markers.auto_detect_structural",
  "markers.max_concurrent",
];
const STREAMING_CARD_KEYS = [
  "hls.segment_ttl_seconds",
  "hls.max_concurrent_sessions",
  "hls.max_sessions_per_user",
  "hls.pause_grace_seconds",
  "hls.teardown_grace_seconds",
  "hls.full_gpu_ladder",
  "hls.audio_passthrough_codecs",
  "hls.output_video_codec",
];
const REMUX_CARD_KEYS = ["remux.max_concurrent", "remux.ttl_seconds"];
const HARDWARE_CARD_KEYS = [
  "hardware.encoding.enabled",
  "hardware.encoding.device",
  "hardware.decoding.enabled",
  "hardware.decoding.device",
];
const ENRICHMENT_CARD_KEYS = [
  "enrichment.metadata_language",
  "enrichment.probe_enabled",
  "enrichment.max_concurrent",
  "enrichment.per_item_timeout_seconds",
  "enrichment.probe_max_concurrent",
  "enrichment.probe_timeout_seconds",
  "providers.tmdb.enabled",
  "providers.tmdb.key",
  "providers.tvdb.enabled",
  "providers.tvdb.key",
];
const EVENTS_CARD_KEYS = ["activity_feed.retention_days", "activity_feed.max_rows"];
const SUBTITLES_CARD_KEYS = [
  "subtitles.pre_extract",
  "subtitles.download.languages",
  "subtitles.opensubtitles.enabled",
  "subtitles.opensubtitles.api_key",
  "subtitles.subdl.enabled",
  "subtitles.subdl.api_key",
];

/** Pick the card's settings from the snapshot, preserving registry order. */
function pickSettings(editable: SettingValueResponse[], keys: readonly string[]): SettingValueResponse[] {
  const byKey = new Map(editable.map((setting) => [setting.key, setting]));
  const picked: SettingValueResponse[] = [];
  for (const key of keys) {
    const setting = byKey.get(key);
    if (setting !== undefined) picked.push(setting);
  }
  return picked;
}

/** The `keys` for every card, in display order — powers the search filter.
 *  Hardware sits right before Playback: the unified acceleration block. */
const CARD_DEFINITIONS = [
  { titleKey: "serverCard", icon: Server, keys: SERVER_CARD_KEYS },
  { titleKey: "session", icon: Timer, keys: SESSION_CARD_KEYS },
  { titleKey: "signInCard", icon: KeyRound, keys: SIGNIN_CARD_KEYS },
  { titleKey: "hardware", icon: Cpu, keys: HARDWARE_CARD_KEYS },
  { titleKey: "playback", icon: Play, keys: PLAYBACK_CARD_KEYS },
  { titleKey: "markers", icon: SkipForward, keys: MARKERS_CARD_KEYS },
  { titleKey: "streamingCard", icon: Radio, keys: STREAMING_CARD_KEYS },
  { titleKey: "remuxCard", icon: FileOutput, keys: REMUX_CARD_KEYS },
  { titleKey: "enrichmentCard", icon: Sparkles, keys: ENRICHMENT_CARD_KEYS },
  { titleKey: "downloads", icon: Download, keys: DOWNLOADS_CARD_KEYS },
  { titleKey: "queue", icon: ListChecks, keys: QUEUE_CARD_KEYS },
  { titleKey: "images", icon: ImageIcon, keys: IMAGES_CARD_KEYS },
  { titleKey: "subtitlesCard", icon: Languages, keys: SUBTITLES_CARD_KEYS },
  { titleKey: "logging", icon: Terminal, keys: LOGGING_CARD_KEYS },
  { titleKey: "events", icon: Activity, keys: EVENTS_CARD_KEYS },
] as const;

type CardTitleKey = (typeof CARD_DEFINITIONS)[number]["titleKey"];

const CARD_TITLES: Record<CardTitleKey, string> = {
  serverCard: strings.settings.settings.serverCard,
  signInCard: strings.settings.settings.signInCard,
  session: strings.settings.settings.session,
  logging: strings.settings.settings.logging,
  downloads: strings.settings.downloads,
  queue: strings.settings.queue,
  images: strings.settings.images,
  playback: strings.settings.playback,
  markers: strings.settings.settings.markersCard,
  hardware: strings.settings.hardware,
  streamingCard: strings.settings.settings.streamingCard,
  remuxCard: strings.settings.settings.remuxCard,
  enrichmentCard: strings.settings.settings.enrichmentCard,
  subtitlesCard: strings.settings.subtitles,
  events: strings.settings.settings.events,
};

/** Does a card match the search query? Matches the card title and every
 *  editable key it owns (label + dotted key). */
function cardMatchesQuery(def: (typeof CARD_DEFINITIONS)[number], editable: SettingValueResponse[], query: string): boolean {
  const q = query.trim().toLowerCase();
  if (q === "") return true;
  if (CARD_TITLES[def.titleKey].toLowerCase().includes(q)) return true;
  return def.keys.some((key) => {
    const setting = editable.find((entry) => entry.key === key);
    if (setting === undefined) return false;
    return key.toLowerCase().includes(q) || settingLabel(key).toLowerCase().includes(q);
  });
}

/** Settings hub — one card per config section, a search box, and the
 *  read-only server context. Cards match the general-settings screen export. */
export function SettingsPage() {
  const { data, isPending, isError, refetch } = useSettings();
  const [query, setQuery] = useState("");

  const editable = data?.editable ?? NO_EDITABLE;
  const readOnly = data?.read_only ?? NO_READ_ONLY;

  // The detected acceleration devices drive the Hardware card's driver
  // dropdowns (read-only value; null when the shape doesn't match).
  const devicesEntry = readOnly.find((entry) => entry.key === "hardware.devices");
  const hardwareDevices: HardwareDevice[] | null =
    devicesEntry !== undefined ? parseHardwareDevices(devicesEntry.value) : null;

  const visibleCards = useMemo(
    () => CARD_DEFINITIONS.filter((def) => cardMatchesQuery(def, editable, query)),
    [editable, query],
  );

  return (
    <AdminPageLayout title={strings.settings.title} body={strings.settings.body} actions={<SettingsModeToggle simple={false} />}>
      {isPending ? (
        <PageSkeleton shape="settings" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <div className="space-y-6">
          <div className="max-w-md">
            <Input
              aria-label={strings.settings.searchPlaceholder}
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={strings.settings.searchPlaceholder}
            />
          </div>

          {visibleCards.length === 0 ? (
            <EmptyState title={strings.settings.searchNoResults(query.trim())} />
          ) : (
            <div className="space-y-6">
              {visibleCards.map((def) => {
                const title = CARD_TITLES[def.titleKey];
                const entries = pickSettings(editable, def.keys);
                return (
                  <SettingsCard
                    key={def.titleKey}
                    title={title}
                    icon={def.icon}
                    settings={entries}
                    hardwareDevices={hardwareDevices ?? undefined}
                    stacked={def.titleKey === "hardware"}
                  >
                    {def.titleKey === "serverCard" && <ServerDetails readOnly={readOnly} />}
                    {def.titleKey === "signInCard" && <OidcPanel readOnly={readOnly} />}
                    {def.titleKey === "session" && <EndSessionsButton />}
                  </SettingsCard>
                );
              })}

              {/* Deferred sections — equal-height panels, so they share a row
                  without the height-mismatch the setting cards would have. */}
              <div className="grid gap-6 lg:grid-cols-2">
                <SettingsCard title={strings.settings.bandwidth} icon={Gauge} settings={[]}>
                  <ComingSoonPanel />
                </SettingsCard>
                <SettingsCard title={strings.settings.power} icon={Zap} settings={[]}>
                  <ComingSoonPanel />
                </SettingsCard>
              </div>
            </div>
          )}
        </div>
      )}
    </AdminPageLayout>
  );
}
