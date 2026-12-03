import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { strings } from "@/lib/strings";

/** Cross-server sync is deferred: an honest not-available panel, no fake pair flow. */
export function AdminSyncPage() {
  return (
    <AdminPageLayout title={strings.settings.syncTitle} body={strings.settings.syncBody}>
      <ComingSoonPanel />
    </AdminPageLayout>
  );
}
