import { Button } from "@/components/ui/Button";
import { Badge } from "@/components/ui/Badge";
import { Switch } from "@/components/ui/Switch";
import { ProviderKeyControl } from "@/features/providers/components/ProviderKeyControl";
import type {
  KeyedProvider,
  ProviderValidationState,
} from "@/features/providers/lib/provider-validation";
import { strings } from "@/lib/strings";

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
  tvmazeEnabled,
  tvmazeSaving,
  tvmazeError,
  onTvmazeChange,
  saving,
  onContinue,
}: ProvidersStepProps) {
  const copy = strings.setup.providers;
  return (
    <div className="mt-8 space-y-5">
      <div>
        <h1 className="text-headline-md font-headline-md text-on-surface">{copy.title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{copy.body}</p>
      </div>

      <div className="max-h-[60vh] space-y-5 overflow-y-auto pe-1">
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
              <label
                id="setup-tmdb-key-label"
                htmlFor="setup-tmdb-key"
                className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant"
              >
                {copy.tmdbKeyLabel}
              </label>
              <ProviderKeyControl
                id="setup-tmdb-key"
                label={copy.tmdbKeyLabel}
                labelledBy="setup-tmdb-key-label"
                value={tmdbKey}
                onChange={onTmdbKeyChange}
                state={tmdbState}
                onTest={onTestTmdb}
                errorMessage={
                  keyErrors.tmdb !== undefined ? copy.saveFailed(keyErrors.tmdb) : undefined
                }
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
              <label
                id="setup-tvdb-key-label"
                htmlFor="setup-tvdb-key"
                className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant"
              >
                {copy.tvdbKeyLabel}
              </label>
              <ProviderKeyControl
                id="setup-tvdb-key"
                label={copy.tvdbKeyLabel}
                labelledBy="setup-tvdb-key-label"
                value={tvdbKey}
                onChange={onTvdbKeyChange}
                state={tvdbState}
                onTest={onTestTvdb}
                errorMessage={
                  keyErrors.tvdb !== undefined ? copy.saveFailed(keyErrors.tvdb) : undefined
                }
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

      <Button variant="accent" className="w-full" onClick={onContinue} disabled={saving}>
        {saving ? copy.saving : strings.setup.continue}
      </Button>
    </div>
  );
}
