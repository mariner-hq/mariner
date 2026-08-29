import { Info } from "lucide-react";
import { Tooltip } from "@/components/ui/Tooltip";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ReadOnlySettingResponse = components["schemas"]["ReadOnlySettingResponse"];

/** Human labels for the read-only server card rows — keys without a dedicated
 *  copy line fall back to the dotted key itself. */
const READ_ONLY_LABELS: Record<string, string> = {
  "server.bind_address": strings.settings.settings.bindAddress,
  "server.port": strings.settings.settings.port,
  "server.tls_enabled": strings.settings.settings.tlsEnabled,
  "server.public_url": strings.settings.settings.publicUrl,
  "database.path": strings.settings.settings.databasePath,
  "database.backups_dir": strings.settings.settings.backupsDir,
  "database.events_path": strings.settings.settings.eventsPath,
  "logging.file": strings.settings.settings.logFile,
};

/** Plain-language explanations for the read-only rows — a tooltip per key so
 *  a non-technical admin knows what each value means (storage-page feedback
 *  applied to settings). */
const READ_ONLY_HINTS: Record<string, string> = {
  "server.bind_address": strings.settings.settings.bindAddressHint,
  "server.port": strings.settings.settings.portHint,
  "server.tls_enabled": strings.settings.settings.tlsHint,
  "server.public_url": strings.settings.settings.publicUrlHint,
  "database.path": strings.settings.settings.databasePathHint,
  "database.backups_dir": strings.settings.settings.backupsDirHint,
  "database.events_path": strings.settings.settings.eventsPathHint,
  "logging.file": strings.settings.settings.logFileHint,
};

/** Cache directory rows — labeled by their config segment so the path shown
 *  is never a raw dotted key, with the storage-page cache tooltips. */
const CACHE_DIR_LABELS: Record<string, string> = {
  downloads: strings.settings.settings.cacheDownloads,
  subtitles: strings.settings.settings.cacheSubtitles,
  hls: strings.settings.settings.cacheHls,
  trickplay: strings.settings.settings.cacheTrickplay,
  images: strings.settings.settings.cacheImages,
  remux: strings.settings.settings.cacheRemux,
};

const CACHE_DIR_HINTS: Record<string, string> = { ...strings.admin.storageReal.cacheHints };

/** Server card rows (excluding the cache directories, grouped separately). */
const SERVER_KEYS = [
  "server.bind_address",
  "server.port",
  "server.tls_enabled",
  "server.public_url",
  "database.path",
  "database.backups_dir",
  "database.events_path",
  "logging.file",
] as const;

/** Cache directories under the server card — labeled by their config segment. */
const CACHE_DIR_KEYS = [
  "downloads.cache_dir",
  "subtitles.cache_dir",
  "hls.cache_dir",
  "trickplay.cache_dir",
  "images.cache_dir",
  "remux.cache_dir",
] as const;

function readOnlyLabel(key: string): string {
  return key in READ_ONLY_LABELS ? READ_ONLY_LABELS[key] : key;
}

function readOnlyValue(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return "";
}

/** One display row — label (with an explainer tooltip) left, value right. */
function ReadOnlyRow({ label, hint, value }: { label: string; hint?: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-4 rounded-lg border border-outline-variant/30 bg-surface px-3.5 py-2.5">
      <span className="flex min-w-0 items-center gap-1.5 text-sm font-medium text-on-surface">
        <span className="truncate">{label}</span>
        {hint !== undefined && (
          <Tooltip content={hint} side="top">
            <button
              type="button"
              aria-label={strings.common.moreInfo}
              className="shrink-0 text-on-surface-variant/60 transition-colors hover:text-on-surface"
            >
              <Info className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
      </span>
      <span className="min-w-0 truncate font-mono text-xs text-on-surface-variant">{value}</span>
    </div>
  );
}

/** The read-only rows of the Server card — bind/port/TLS/URL, database paths,
 *  and the cache directories, each with a plain-language tooltip. Rows are
 *  two-up on desktop so the card stays compact next to the single name field. */
export function ServerDetails({ readOnly }: { readOnly: ReadOnlySettingResponse[] }) {
  const byKey = new Map(readOnly.map((entry) => [entry.key, entry.value]));
  return (
    <div className="space-y-3 border-t border-outline-variant/30 pt-5">
      <h3 className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
        {strings.settings.settings.readOnlyCard}
      </h3>
      <div className="grid gap-2 sm:grid-cols-2">
        {SERVER_KEYS.map((key) => (
          <ReadOnlyRow key={key} label={readOnlyLabel(key)} hint={READ_ONLY_HINTS[key]} value={readOnlyValue(byKey.get(key))} />
        ))}
      </div>
      <h3 className="pt-2 text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
        {strings.settings.settings.cacheDirs}
      </h3>
      <div className="grid gap-2 sm:grid-cols-2">
        {CACHE_DIR_KEYS.map((key) => {
          const segment = key.split(".")[0];
          return (
            <ReadOnlyRow
              key={key}
              label={CACHE_DIR_LABELS[segment] ?? segment}
              hint={CACHE_DIR_HINTS[segment]}
              value={readOnlyValue(byKey.get(key))}
            />
          );
        })}
      </div>
    </div>
  );
}
