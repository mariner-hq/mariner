import { useState } from "react";
import { useSettings, useUpdateSetting } from "@/hooks/use-settings";
import { useProviderKeyValidation } from "@/features/providers/hooks/use-provider-key-validation";
import type {
  KeyedProvider,
  ProviderValidationState,
} from "@/features/providers/lib/provider-validation";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SettingsResponse = components["schemas"]["SettingsResponse"];
type CredentialDisposition = components["schemas"]["CredentialDispositionResponse"];

export type ProviderKeySource = "default" | "file" | "env" | "db";

export interface ProviderKeySnapshotInfo {
  isSet: boolean;
  source: ProviderKeySource;
  credentialStatus?: CredentialDisposition;
}

const PROVIDER_KEY_SETTINGS: Record<KeyedProvider, string> = {
  tmdb: "providers.tmdb.key",
  tvdb: "providers.tvdb.key",
};

function parseProviderSource(source: string | undefined): ProviderKeySource {
  if (source === "file" || source === "env" || source === "db") return source;
  return "default";
}

function parseCredentialStatus(
  status: string | null | undefined,
): CredentialDisposition | undefined {
  if (status === "valid" || status === "unverified" || status === "rejected") return status;
  return undefined;
}

function providerKeySnapshot(
  settings: SettingsResponse | undefined,
  provider: KeyedProvider,
): ProviderKeySnapshotInfo {
  const entry = settings?.editable.find((item) => item.key === PROVIDER_KEY_SETTINGS[provider]);
  return {
    isSet: entry?.is_set === true,
    source: parseProviderSource(entry?.source),
    credentialStatus: parseCredentialStatus(entry?.credential_status),
  };
}

export interface UseWizardProvidersResult {
  tmdbKey: string;
  tvdbKey: string;
  setTmdbKey: (value: string) => void;
  setTvdbKey: (value: string) => void;
  validation: Record<KeyedProvider, ProviderValidationState>;
  testKey: (provider: KeyedProvider) => Promise<void>;
  saving: boolean;
  keyErrors: Partial<Record<KeyedProvider, string>>;
  providerKeys: Record<KeyedProvider, ProviderKeySnapshotInfo>;
  settingsLoading: boolean;
  settingsError: boolean;
  retrySettings: () => Promise<void>;
  tvmazeEnabled: boolean;
  tvmazeSaving: boolean;
  tvmazeError: string | null;
  changeTvmaze: (enabled: boolean) => Promise<void>;
  saveKeys: () => Promise<boolean>;
}

function errorMessage(error: unknown): string {
  return isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError;
}

/** Providers step state: draft keys, live checks, the TVmaze opt-in toggle,
 *  and saving entered keys through the validated settings API. */
export function useWizardProviders(): UseWizardProvidersResult {
  const saveSetting = useUpdateSetting();
  const settingsQuery = useSettings();
  const keyValidation = useProviderKeyValidation();

  const settingsSnapshot = settingsQuery.data;
  const serverTvmazeEnabled =
    settingsSnapshot?.editable.find((entry) => entry.key === "providers.tvmaze.enabled")
      ?.value === true;
  const providerKeys: Record<KeyedProvider, ProviderKeySnapshotInfo> = {
    tmdb: providerKeySnapshot(settingsSnapshot, "tmdb"),
    tvdb: providerKeySnapshot(settingsSnapshot, "tvdb"),
  };
  // Loading covers the initial snapshot and a retry after an error when no data
  // has loaded yet. A background refetch keeps the existing snapshot usable.
  const settingsLoading =
    settingsQuery.isPending || (settingsQuery.isFetching && settingsSnapshot === undefined);
  // Only a failure before any snapshot loads blocks the step. A failed background
  // refetch keeps the last snapshot in place.
  const settingsError = settingsQuery.isError && settingsSnapshot === undefined;

  async function retrySettings(): Promise<void> {
    await settingsQuery.refetch();
  }

  const [tmdbKey, setTmdbKeyState] = useState("");
  const [tvdbKey, setTvdbKeyState] = useState("");
  const [saving, setSaving] = useState(false);
  const [keyErrors, setKeyErrors] = useState<Partial<Record<KeyedProvider, string>>>({});
  const [tvmazeDraft, setTvmazeDraft] = useState<boolean | null>(null);
  const [tvmazeSaving, setTvmazeSaving] = useState(false);
  const [tvmazeError, setTvmazeError] = useState<string | null>(null);
  const tvmazeEnabled = tvmazeDraft ?? serverTvmazeEnabled;

  function setTmdbKey(value: string) {
    setTmdbKeyState(value);
    keyValidation.reset("tmdb");
  }

  function setTvdbKey(value: string) {
    setTvdbKeyState(value);
    keyValidation.reset("tvdb");
  }

  async function testKey(provider: KeyedProvider) {
    await keyValidation.testKey(provider, provider === "tmdb" ? tmdbKey : tvdbKey);
  }

  async function changeTvmaze(enabled: boolean) {
    if (tvmazeSaving) return;
    setTvmazeError(null);
    setTvmazeSaving(true);
    try {
      await saveSetting.mutateAsync({
        key: "providers.tvmaze.enabled",
        value: enabled,
      });
      setTvmazeDraft(enabled);
    } catch (error) {
      setTvmazeError(errorMessage(error));
    } finally {
      setTvmazeSaving(false);
    }
  }

  async function saveKeys(): Promise<boolean> {
    const pending: Array<{ provider: KeyedProvider; settingKey: string; value: string }> = [];
    if (tmdbKey.trim() !== "") {
      pending.push({ provider: "tmdb", settingKey: "providers.tmdb.key", value: tmdbKey });
    }
    if (tvdbKey.trim() !== "") {
      pending.push({ provider: "tvdb", settingKey: "providers.tvdb.key", value: tvdbKey });
    }
    if (pending.length === 0) return true;

    setSaving(true);
    setKeyErrors({});
    const results = await Promise.allSettled(
      pending.map((item) =>
        saveSetting.mutateAsync({ key: item.settingKey, value: item.value }),
      ),
    );
    const nextErrors: Partial<Record<KeyedProvider, string>> = {};
    let ok = true;
    results.forEach((result, index) => {
      const item = pending[index];
      if (result.status === "rejected") {
        ok = false;
        nextErrors[item.provider] = errorMessage(result.reason);
        return;
      }
      if (item.provider === "tmdb") setTmdbKeyState("");
      else setTvdbKeyState("");
      keyValidation.reset(item.provider);
    });
    setSaving(false);
    setKeyErrors(nextErrors);
    return ok;
  }

  return {
    tmdbKey,
    tvdbKey,
    setTmdbKey,
    setTvdbKey,
    validation: keyValidation.states,
    testKey,
    saving,
    keyErrors,
    providerKeys,
    settingsLoading,
    settingsError,
    retrySettings,
    tvmazeEnabled,
    tvmazeSaving,
    tvmazeError,
    changeTvmaze,
    saveKeys,
  };
}
