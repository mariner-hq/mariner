import { useCallback, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import {
  INITIAL_PROVIDER_VALIDATION,
  validationStateFromError,
  validationStateFromResult,
  type KeyedProvider,
  type ProviderValidationState,
} from "../lib/provider-validation";

export interface UseProviderKeyValidationResult {
  states: Record<KeyedProvider, ProviderValidationState>;
  testKey: (provider: KeyedProvider, key: string) => Promise<void>;
  reset: (provider: KeyedProvider) => void;
}

/** Tests a provider key through the admin-only validation endpoint without
 *  persisting it. Each provider keeps its own explicit async state. */
export function useProviderKeyValidation(): UseProviderKeyValidationResult {
  const [states, setStates] = useState<Record<KeyedProvider, ProviderValidationState>>(
    INITIAL_PROVIDER_VALIDATION,
  );
  const { mutateAsync } = useMutation({
    mutationFn: async ({ provider, key }: { provider: KeyedProvider; key: string }) =>
      assertOk(await client.settings.providers.validate.post(provider, { key })),
  });

  const setState = useCallback((provider: KeyedProvider, state: ProviderValidationState) => {
    setStates((current) => ({ ...current, [provider]: state }));
  }, []);

  const testKey = useCallback(
    async (provider: KeyedProvider, key: string) => {
      if (key.trim() === "") return;
      setState(provider, { status: "testing" });
      try {
        const result = await mutateAsync({ provider, key });
        setState(provider, validationStateFromResult(result.status));
      } catch (error) {
        setState(provider, validationStateFromError(error));
      }
    },
    [mutateAsync, setState],
  );

  const reset = useCallback(
    (provider: KeyedProvider) => {
      setState(provider, { status: "idle" });
    },
    [setState],
  );

  return { states, testKey, reset };
}
