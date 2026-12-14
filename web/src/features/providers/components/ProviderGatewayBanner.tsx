import { strings } from "@/lib/strings";

export interface ProviderGatewayBannerProps {
  pending: boolean;
  error: string | null;
}

/** Surfaces the async provider gateway rebuild state on settings screens so a
 *  rejected or in-flight configuration change is never hidden in logs only. */
export function ProviderGatewayBanner({ pending, error }: ProviderGatewayBannerProps) {
  if (!pending && error === null) return null;
  return (
    <div className="space-y-2">
      {pending && (
        <p
          role="status"
          className="rounded-lg border border-outline-variant/30 bg-surface-container-low px-3 py-2 text-xs text-on-surface-variant"
        >
          {strings.settings.providerGatewayPending}
        </p>
      )}
      {error !== null && (
        <p
          role="alert"
          className="rounded-lg border border-error/40 bg-error/10 px-3 py-2 text-xs text-error"
        >
          {error}
        </p>
      )}
    </div>
  );
}
