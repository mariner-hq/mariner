import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";
import { strings } from "@/lib/strings";

/** Honest deferral: not built, and nothing here is simulated. */
export function ScreenTimeTab() {
  return (
    <section aria-label={strings.admin.users.screenTime}>
      <ComingSoonPanel />
    </section>
  );
}
