import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useSettings } from "@/hooks/use-settings";
import { strings } from "@/lib/strings";
import { SettingsModeToggle } from "@/pages/admin/settings/SettingsModeToggle";
import { SimpleSettingsSection } from "@/pages/admin/settings/SimpleSettingsSection";
import { SIMPLE_SECTIONS } from "@/pages/admin/settings/simple-settings";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Stable empty snapshot — `data?.editable ?? …` must not mint a new array
 *  per render or the section lookups churn (ADR-041). */
const NO_EDITABLE: SettingValueResponse[] = [];

/** The non-technical settings view — a curated, plain-language subset of the
 *  editable registry with no dotted keys, source badges, or reset controls.
 *  Mounted at `/admin/settings/simple`, toggled from the advanced page's
 *  header (and vice versa). */
export function SettingsSimplePage() {
  const { data, isPending, isError, refetch } = useSettings();
  const editable = data?.editable ?? NO_EDITABLE;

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
          {SIMPLE_SECTIONS.map((section) => {
            // A section whose keys are all missing from the snapshot renders
            // nothing — don't show a bare titled box for it.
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
