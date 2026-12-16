import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

export const KEYED_PROVIDERS = ["tmdb", "tvdb"] as const;

export type KeyedProvider = (typeof KEYED_PROVIDERS)[number];

export type ProviderValidationState =
  | { status: "idle" }
  | { status: "testing" }
  | { status: "valid" }
  | { status: "unverified" }
  | { status: "invalid"; message: string }
  | { status: "error"; message: string };

export const INITIAL_PROVIDER_VALIDATION: Record<KeyedProvider, ProviderValidationState> = {
  tmdb: { status: "idle" },
  tvdb: { status: "idle" },
};

export function keyedProviderForSettingKey(key: string): KeyedProvider | null {
  if (key === "providers.tmdb.key") return "tmdb";
  if (key === "providers.tvdb.key") return "tvdb";
  return null;
}

export function validationStateFromResult(status: string): ProviderValidationState {
  if (status === "valid") return { status: "valid" };
  if (status === "unverified") return { status: "unverified" };
  return { status: "error", message: strings.providers.unexpectedResponse };
}

export function validationStateFromError(error: unknown): ProviderValidationState {
  const message = isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError;
  if (isApiError(error) && error.code === "invalid_credentials") {
    return { status: "invalid", message };
  }
  return { status: "error", message };
}
