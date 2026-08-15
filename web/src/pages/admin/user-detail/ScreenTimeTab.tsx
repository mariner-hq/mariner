import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { strings } from "@/lib/strings";

/** Screen-time limits — honest deferral (MAR-066 is not built; nothing here
 *  is simulated). */
export function ScreenTimeTab() {
  return (
    <section aria-label={strings.admin.users.screenTime}>
      <ComingSoonPanel feature="MAR-066" />
    </section>
  );
}
