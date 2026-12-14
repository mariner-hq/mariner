import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useSettings } from "@/hooks/use-settings";
import { strings } from "@/lib/strings";
import { SettingsModeToggle } from "@/pages/admin/settings/SettingsModeToggle";
import { ProviderGatewayBanner } from "@/features/providers/components/ProviderGatewayBanner";
import { SimpleSettingsSection } from "@/pages/admin/settings/SimpleSettingsSection";
import { SIMPLE_SECTIONS } from "@/pages/admin/settings/simple-settings";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Stable empty snapshot — a fresh `[]` per render would churn the section lookups. */
const NO_EDITABLE: SettingValueResponse[] = [];

/** The non-technical settings view — a curated, plain-language subset of the
 *  editable registry, with no dotted keys, source badges, or reset controls. */
export function SettingsSimplePage() {
  const { data, isPending, isError, refetch } = useSettings();
  const editable = data?.editable ?? NO_EDITABLE;
  const gatewayPending = data?.provider_gateway_pending === true;
  const gatewayError = data?.provider_gateway_error ?? null;

  return (
    <AdminPageLayout
      title={strings.settings.title}
      body={strings.settings.simple.body}
      actions={<SettingsModeToggle simple />}
    >
      {isPending ? (
        <PageSkeleton shape="settings" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <div className="space-y-6">
          <ProviderGatewayBanner pending={gatewayPending} error={gatewayError} />
          {SIMPLE_SECTIONS.map((section) => {
            // A section whose keys are all missing from the snapshot renders nothing.
            const present = section.settings.filter((def) =>
              editable.some((entry) => entry.key === def.key),
            );
            if (present.length === 0) return null;
            return (
              <SimpleSettingsSection
                key={section.title}
                title={section.title}
                defs={present}
                settings={editable}
              />
            );
          })}
        </div>
      )}
    </AdminPageLayout>
  );
}
