import { Badge } from "@/components/ui/Badge";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ReadOnlySettingResponse = components["schemas"]["ReadOnlySettingResponse"];

/** The Sign-in card's read-only context — OIDC status + configured providers. */
export function OidcPanel({ readOnly }: { readOnly: ReadOnlySettingResponse[] }) {
  const byKey = new Map(readOnly.map((entry) => [entry.key, entry.value]));
  const oidcEnabled = byKey.get("oidc.enabled") === true;
  const issuerUrl = typeof byKey.get("oidc.issuer_url") === "string" ? String(byKey.get("oidc.issuer_url")) : "";
  const providerValue = byKey.get("providers.configured");
  const providerNames = Array.isArray(providerValue)
    ? providerValue.filter((name): name is string => typeof name === "string")
    : [];

  return (
    <div className="space-y-4 border-t border-outline-variant/30 pt-5">
      <div>
        <div className="flex items-center gap-2">
          <span
            className={`h-2 w-2 rounded-full ${oidcEnabled ? "bg-accent-sea-glass" : "bg-outline-variant"}`}
            aria-hidden="true"
          />
          <h3 className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.settings.settings.oidcCard}
          </h3>
        </div>
        <p className="mt-1.5 text-sm text-on-surface">
          {oidcEnabled ? strings.settings.settings.oidcConfigured : strings.settings.settings.oidcNotConfigured}
        </p>
        {oidcEnabled && issuerUrl !== "" && (
          <p className="mt-0.5 truncate font-mono text-xs text-on-surface-variant" title={issuerUrl}>
            {strings.settings.settings.oidcIssuer}: {issuerUrl}
          </p>
        )}
        <p className="mt-1 text-xs text-on-surface-variant">{strings.settings.settings.oidcRestartNote}</p>
      </div>

      <div>
        <h3 className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.settings.settings.providersConfigured}
        </h3>
        {providerNames.length > 0 ? (
          <div className="mt-2 flex flex-wrap gap-2">
            {providerNames.map((name) => (
              <Badge key={name} variant="outline">
                {name}
              </Badge>
            ))}
          </div>
        ) : (
          <p className="mt-1.5 text-xs text-on-surface-variant">{strings.admin.healthReal.providerEmpty}</p>
        )}
      </div>
    </div>
  );
}
