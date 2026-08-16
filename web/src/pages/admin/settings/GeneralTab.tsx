import { Badge } from "@/components/ui/Badge";
import { SettingsRow } from "@/pages/admin/settings/SettingsRow";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];
type ReadOnlySettingResponse = components["schemas"]["ReadOnlySettingResponse"];

/** Human labels for the read-only server card rows — keys without a dedicated
 *  copy line (e.g. `server.port`) fall back to the dotted key itself. */
const READ_ONLY_LABELS: Record<string, string> = {
  "server.bind_address": strings.settings.settings.bindAddress,
  "server.port": strings.settings.settings.port,
  "server.tls_enabled": strings.settings.settings.tlsEnabled,
  "server.public_url": strings.settings.settings.publicUrl,
  "database.path": strings.settings.settings.databasePath,
  "database.backups_dir": strings.settings.settings.backupsDir,
};

/** Cache directory rows under the server card — labeled by their config
 *  segment so the path shown is never a raw dotted key. */
const CACHE_DIR_LABELS: Record<string, string> = {
  downloads: strings.settings.settings.cacheDownloads,
  subtitles: strings.settings.settings.cacheSubtitles,
  hls: strings.settings.settings.cacheHls,
  trickplay: strings.settings.settings.cacheTrickplay,
};

/** Server card rows (excluding the cache directories, grouped separately). */
const SERVER_KEYS = [
  "server.bind_address",
  "server.port",
  "server.tls_enabled",
  "server.public_url",
  "database.path",
  "database.backups_dir",
] as const;

/** Cache directories under the server card — labeled by their config segment. */
const CACHE_DIR_KEYS = ["downloads.cache_dir", "subtitles.cache_dir", "hls.cache_dir", "trickplay.cache_dir"] as const;

function readOnlyLabel(key: string): string {
  return key in READ_ONLY_LABELS ? READ_ONLY_LABELS[key] : key;
}

function readOnlyValue(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return "";
}

/** One display row — label left, value right. */
function ReadOnlyRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-4 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3.5">
      <span className="text-sm font-medium text-on-surface">{label}</span>
      <span className="truncate text-sm text-on-surface-variant">{value}</span>
    </div>
  );
}

/** General settings — the editable general keys plus the read-only server,
 *  OIDC, and provider cards. */
export function GeneralTab({
  editable,
  readOnly,
}: {
  editable: SettingValueResponse[];
  readOnly: ReadOnlySettingResponse[];
}) {
  const entries = editable.filter((setting) => setting.section === "general");
  const byKey = new Map(readOnly.map((entry) => [entry.key, entry.value]));
  const oidcEnabled = byKey.get("oidc.enabled") === true;
  const providerValue = byKey.get("providers.configured");
  const providerNames = Array.isArray(providerValue)
    ? providerValue.filter((name): name is string => typeof name === "string")
    : [];

  return (
    <div className="space-y-4">
      {entries.map((setting) => (
        <SettingsRow key={setting.key} setting={setting} />
      ))}

      <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.settings.settings.readOnlyCard}</h2>
        <div className="mt-4 space-y-2">
          {SERVER_KEYS.map((key) => (
            <ReadOnlyRow key={key} label={readOnlyLabel(key)} value={readOnlyValue(byKey.get(key))} />
          ))}
          <p className="pt-3 text-label-md uppercase tracking-wider text-on-surface-variant">{strings.settings.settings.cacheDirs}</p>
          {CACHE_DIR_KEYS.map((key) => (
            <ReadOnlyRow
              key={key}
              label={CACHE_DIR_LABELS[key.split(".")[0]] ?? key.split(".")[0]}
              value={readOnlyValue(byKey.get(key))}
            />
          ))}
        </div>
      </section>

      <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.settings.settings.oidcCard}</h2>
        <p className="mt-2 text-sm text-on-surface">{oidcEnabled ? strings.settings.settings.oidcConfigured : strings.settings.settings.oidcNotConfigured}</p>
        <p className="mt-1 text-xs text-on-surface-variant">{strings.settings.settings.oidcRestartNote}</p>
      </section>

      <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.settings.settings.providersConfigured}</h2>
        <div className="mt-3 flex flex-wrap gap-2">
          {providerNames.map((name) => (
            <Badge key={name} variant="outline">
              {name}
            </Badge>
          ))}
        </div>
      </section>
    </div>
  );
}
