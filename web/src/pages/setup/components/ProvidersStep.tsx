import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Badge } from "@/components/ui/Badge";
import { Switch } from "@/components/ui/Switch";
import { ProviderKeyControl } from "@/features/providers/components/ProviderKeyControl";
import type {
  KeyedProvider,
  ProviderValidationState,
} from "@/features/providers/lib/provider-validation";
import { strings } from "@/lib/strings";
import type { ProviderKeySnapshotInfo } from "../use-wizard-providers";

export interface ProvidersStepProps {
  tmdbKey: string;
  tvdbKey: string;
  onTmdbKeyChange: (value: string) => void;
  onTvdbKeyChange: (value: string) => void;
  tmdbState: ProviderValidationState;
  tvdbState: ProviderValidationState;
  onTestTmdb: () => void;
  onTestTvdb: () => void;
  keyErrors: Partial<Record<KeyedProvider, string>>;
  tmdbKeyInfo: ProviderKeySnapshotInfo;
  tvdbKeyInfo: ProviderKeySnapshotInfo;
  settingsLoading: boolean;
  settingsError: boolean;
  onRetrySettings: () => void | Promise<void>;
  tvmazeEnabled: boolean;
  tvmazeSaving: boolean;
  tvmazeError: string | null;
  onTvmazeChange: (enabled: boolean) => void;
  saving: boolean;
  onContinue: () => void;
}

function IncludedProvider({ name, body }: { name: string; body: string }) {
  return (
    <div className="flex items-start justify-between gap-3 rounded-lg border border-outline-variant/30 bg-surface-container-low px-3 py-2.5">
      <div className="min-w-0">
        <p className="text-label-md font-label-md text-on-surface">{name}</p>
        <p className="text-xs text-on-surface-variant">{body}</p>
      </div>
      <Badge variant="muted">{strings.setup.providers.included}</Badge>
    </div>
  );
}

/** Wizard step 2: metadata providers grouped by media type, with live key
 *  testing for the keyed providers and the TVmaze opt-in toggle. */
export function ProvidersStep({
  tmdbKey,
  tvdbKey,
  onTmdbKeyChange,
  onTvdbKeyChange,
  tmdbState,
  tvdbState,
  onTestTmdb,
  onTestTvdb,
  keyErrors,
  tmdbKeyInfo,
  tvdbKeyInfo,
  settingsLoading,
  settingsError,
  onRetrySettings,
  tvmazeEnabled,
  tvmazeSaving,
  tvmazeError,
  onTvmazeChange,
  saving,
  onContinue,
}: ProvidersStepProps) {
  const [retrying, setRetrying] = useState(false);
  const copy = strings.setup.providers;
  const controlsDisabled = settingsLoading || settingsError;
  const showSettingsError = settingsError || retrying;
  const placeholder = controlsDisabled
    ? settingsLoading
      ? strings.common.loading
      : copy.settingsUnavailable
    : undefined;

  function sourceLabel(info: ProviderKeySnapshotInfo): string | null {
    if (!info.isSet || info.source === "default") return null;
    if (info.source === "env") return copy.sourceEnv;
    if (info.source === "file") return copy.sourceFile;
    return copy.sourceDb;
  }

  function overrideHint(info: ProviderKeySnapshotInfo, draft: string): string | undefined {
    if (controlsDisabled || !info.isSet || draft.trim() === "") return undefined;
    if (info.source === "env") return copy.overrideEnv;
    if (info.source === "file") return copy.overrideFile;
    return undefined;
  }

  async function handleRetry() {
    if (retrying) return;
    setRetrying(true);
    try {
      await onRetrySettings();
    } finally {
      setRetrying(false);
    }
  }

  const tmdbSource = controlsDisabled ? null : sourceLabel(tmdbKeyInfo);
  const tvdbSource = controlsDisabled ? null : sourceLabel(tvdbKeyInfo);
  return (
    <div className="mt-8 space-y-5">
      <div>
        <h1 className="text-headline-md font-headline-md text-on-surface">{copy.title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{copy.body}</p>
      </div>

      <div className="max-h-[60vh] space-y-5 overflow-y-auto pe-1">
        {settingsLoading && (
          <p role="status" className="text-xs text-on-surface-variant">
            {copy.checkingKeys}
          </p>
        )}
        {showSettingsError && (
          <div
            role="alert"
            className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-error/40 bg-error/10 px-3 py-2.5"
          >
            <p className="text-xs text-error">{copy.settingsLoadFailed}</p>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => void handleRetry()}
              aria-busy={retrying ? true : undefined}
            >
              {strings.error.retry}
            </Button>
          </div>
        )}
        <section aria-label={copy.groups.moviesTv} className="space-y-3">
          <h2 className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
            {copy.groups.moviesTv}
          </h2>

          <div className="space-y-3 rounded-lg border border-accent-sea-glass/40 bg-surface-container-low px-3 py-3">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-label-md font-label-md text-on-surface">{copy.tmdbName}</h3>
              <Badge variant="accent">{copy.recommended}</Badge>
            </div>
            <p className="text-xs font-medium text-on-surface">{copy.tmdbCredentialType}</p>
            <p className="text-xs text-on-surface-variant">{copy.tmdbBody}</p>
            <a
              href={copy.tmdbSignupUrl}
              target="_blank"
              rel="noreferrer noopener"
              className="inline-block text-xs font-medium text-accent-sea-glass underline underline-offset-2"
            >
              {copy.tmdbSignupLabel}
            </a>
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center gap-2">
                <label
                  id="setup-tmdb-key-label"
                  htmlFor="setup-tmdb-key"
                  className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant"
                >
                  {copy.tmdbKeyLabel}
                </label>
                {tmdbSource !== null && (
                  <Badge id="setup-tmdb-key-source" variant="muted">
                    {tmdbSource}
                  </Badge>
                )}
              </div>
              <ProviderKeyControl
                id="setup-tmdb-key"
                label={copy.tmdbKeyLabel}
                labelledBy="setup-tmdb-key-label"
                value={tmdbKey}
                onChange={onTmdbKeyChange}
                isSet={tmdbKeyInfo.isSet}
                state={tmdbState}
                onTest={onTestTmdb}
                errorMessage={
                  keyErrors.tmdb !== undefined ? copy.saveFailed(keyErrors.tmdb) : undefined
                }
                hint={overrideHint(tmdbKeyInfo, tmdbKey)}
                allowClear={false}
                disabled={controlsDisabled}
                placeholder={placeholder}
                sourceId={tmdbSource !== null ? "setup-tmdb-key-source" : undefined}
                storedStatus={controlsDisabled ? undefined : tmdbKeyInfo.credentialStatus}
              />
            </div>
          </div>

          <div className="space-y-2.5 rounded-lg border border-outline-variant/30 bg-surface-container-low px-3 py-3">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-label-md font-label-md text-on-surface">{copy.tvdbName}</h3>
              <Badge variant="outline">{copy.advanced}</Badge>
            </div>
            <p className="text-xs text-on-surface-variant">{copy.tvdbBody}</p>
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center gap-2">
                <label
                  id="setup-tvdb-key-label"
                  htmlFor="setup-tvdb-key"
                  className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant"
                >
                  {copy.tvdbKeyLabel}
                </label>
                {tvdbSource !== null && (
                  <Badge id="setup-tvdb-key-source" variant="muted">
                    {tvdbSource}
                  </Badge>
                )}
              </div>
              <ProviderKeyControl
                id="setup-tvdb-key"
                label={copy.tvdbKeyLabel}
                labelledBy="setup-tvdb-key-label"
                value={tvdbKey}
                onChange={onTvdbKeyChange}
                isSet={tvdbKeyInfo.isSet}
                state={tvdbState}
                onTest={onTestTvdb}
                errorMessage={
                  keyErrors.tvdb !== undefined ? copy.saveFailed(keyErrors.tvdb) : undefined
                }
                hint={overrideHint(tvdbKeyInfo, tvdbKey)}
                allowClear={false}
                disabled={controlsDisabled}
                placeholder={placeholder}
                sourceId={tvdbSource !== null ? "setup-tvdb-key-source" : undefined}
                storedStatus={controlsDisabled ? undefined : tvdbKeyInfo.credentialStatus}
              />
            </div>
          </div>

          <IncludedProvider name={copy.wikipediaName} body={copy.wikipediaBody} />
        </section>

        <section aria-label={copy.groups.tv} className="space-y-3">
          <h2 className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
            {copy.groups.tv}
          </h2>
          <div className="flex items-start justify-between gap-3 rounded-lg border border-outline-variant/30 bg-surface-container-low px-3 py-3">
            <div className="min-w-0">
              <p className="text-label-md font-label-md text-on-surface">{copy.tvmazeName}</p>
              <p className="text-xs text-on-surface-variant">{copy.tvmazeBody}</p>
              {tvmazeError !== null && (
                <p role="alert" className="mt-1 text-xs text-error">
                  {copy.tvmazeFailed(tvmazeError)}
                </p>
              )}
            </div>
            <Switch
              checked={tvmazeEnabled}
              onCheckedChange={onTvmazeChange}
              label={copy.tvmazeToggle}
              disabled={tvmazeSaving}
            />
          </div>
        </section>

        <section aria-label={copy.groups.music} className="space-y-3">
          <h2 className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
            {copy.groups.music}
          </h2>
          <IncludedProvider name={copy.musicbrainzName} body={copy.musicbrainzBody} />
          <IncludedProvider name={copy.itunesName} body={copy.itunesBody} />
        </section>
      </div>

      <Button
        variant="accent"
        className="w-full"
        onClick={onContinue}
        disabled={saving || controlsDisabled}
      >
        {saving ? copy.saving : strings.setup.continue}
      </Button>
    </div>
  );
}
