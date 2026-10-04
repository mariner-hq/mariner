import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { strings } from "@/lib/strings";

/** Screen-time limits — honest deferral ( is not built; nothing here
 *  is simulated). */
export function ScreenTimeTab() {
  return (
    <section aria-label={strings.admin.users.screenTime}>
      <ComingSoonPanel />
    </section>
  );
}
