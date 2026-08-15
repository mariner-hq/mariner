import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { strings } from "@/lib/strings";

/** Request inbox — deferred (MAR-079): honest not-available panel, no fake
 *  inbox or send form. */
export function AdminRequestsPage() {
  return (
    <AdminPageLayout title={strings.guest.inbox} body={strings.guest.requestBody}>
      <ComingSoonPanel feature="MAR-079" />
    </AdminPageLayout>
  );
}
