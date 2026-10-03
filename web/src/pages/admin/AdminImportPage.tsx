import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { strings } from "@/lib/strings";

/** Import — deferred : honest not-available panel, no fake wizard. */
export function AdminImportPage() {
  return (
    <AdminPageLayout title={strings.admin.import.title} body={strings.admin.import.subtitle}>
      <ComingSoonPanel />
    </AdminPageLayout>
  );
}
