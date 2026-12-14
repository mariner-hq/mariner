import { useState } from "react";
import { useUpdateSetting } from "@/hooks/use-settings";
import { useProviderKeyValidation } from "@/features/providers/hooks/use-provider-key-validation";
import type {
  KeyedProvider,
  ProviderValidationState,
} from "@/features/providers/lib/provider-validation";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

export interface UseWizardProvidersResult {
  tmdbKey: string;
  tvdbKey: string;
  setTmdbKey: (value: string) => void;
  setTvdbKey: (value: string) => void;
  validation: Record<KeyedProvider, ProviderValidationState>;
  testKey: (provider: KeyedProvider) => Promise<void>;
  saving: boolean;
  keyErrors: Partial<Record<KeyedProvider, string>>;
  tvmazeEnabled: boolean;
  tvmazeSaving: boolean;
  tvmazeError: string | null;
  changeTvmaze: (enabled: boolean) => Promise<void>;
  saveKeys: () => Promise<boolean>;
}

function errorMessage(error: unknown): string {
  return isApiError(error) ? error.message : strings.common.unknownError;
}

/** Providers step state: draft keys, live checks, the TVmaze opt-in toggle,
 *  and saving entered keys through the validated settings API. */
export function useWizardProviders(): UseWizardProvidersResult {
  const saveSetting = useUpdateSetting();
  const saveTvmazeSetting = useUpdateSetting();
  const keyValidation = useProviderKeyValidation();

  const [tmdbKey, setTmdbKeyState] = useState("");
  const [tvdbKey, setTvdbKeyState] = useState("");
  const [saving, setSaving] = useState(false);
  const [keyErrors, setKeyErrors] = useState<Partial<Record<KeyedProvider, string>>>({});
  const [tvmazeEnabled, setTvmazeEnabled] = useState(false);
  const [tvmazeSaving, setTvmazeSaving] = useState(false);
  const [tvmazeError, setTvmazeError] = useState<string | null>(null);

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
      await saveTvmazeSetting.mutateAsync({
        key: "providers.tvmaze.enabled",
        value: enabled,
      });
      setTvmazeEnabled(enabled);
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
    const nextErrors: Partial<Record<KeyedProvider, string>> = {};
    let ok = true;
    for (const item of pending) {
      try {
        await saveSetting.mutateAsync({ key: item.settingKey, value: item.value });
      } catch (error) {
        ok = false;
        nextErrors[item.provider] = errorMessage(error);
      }
    }
    setSaving(false);
    setKeyErrors(nextErrors);
    if (ok) {
      setTmdbKeyState("");
      setTvdbKeyState("");
      keyValidation.reset("tmdb");
      keyValidation.reset("tvdb");
    }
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
    tvmazeEnabled,
    tvmazeSaving,
    tvmazeError,
    changeTvmaze,
    saveKeys,
  };
}
