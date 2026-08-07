import { useEffect, useState } from "react";
import { Check, Loader2, RefreshCw } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** The frequency vocabulary — typed once so the Select options and the state
 *  never drift (no key cast at the call site). */
const FREQUENCY_OPTIONS = [
  { value: "hourly", label: strings.admin.sync.frequencies.hourly },
  { value: "daily", label: strings.admin.sync.frequencies.daily },
  { value: "weekly", label: strings.admin.sync.frequencies.weekly },
] as const;

/** Pair with another Mariner server (12 server sync). */
export function AdminSyncPage() {
  const [address, setAddress] = useState<string>(strings.settings.syncAddressPlaceholder);
  const [pairing, setPairing] = useState(false);
  const [paired, setPaired] = useState(false);
  const [frequency, setFrequency] = useState("hourly");

  // Effect-owned pair timer — cleared on unmount.
  useEffect(() => {
    if (!pairing) return;
    const timeout = window.setTimeout(() => {
      setPairing(false);
      setPaired(true);
    }, 1_600);
    return () => window.clearTimeout(timeout);
  }, [pairing]);

  return (
    <AdminPageLayout title={strings.settings.syncTitle} body={strings.settings.syncBody} className="mx-auto max-w-2xl">
      <section className="space-y-4 rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <label htmlFor="sync-address" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.settings.serverAddress}
        </label>
        <input
          id="sync-address"
          value={address}
          onChange={(event) => setAddress(event.target.value)}
          disabled={paired}
          className={cn(adminInputClasses, "disabled:opacity-50")}
        />
        <div className="flex items-center justify-between">
          <span className="text-sm font-medium text-on-surface">{strings.settings.syncFrequency}</span>
          <Select
            aria-label={strings.settings.syncFrequency}
            value={frequency}
            onChange={(event) => setFrequency(event.target.value)}
            options={FREQUENCY_OPTIONS}
          />
        </div>
        <Button variant="accent" className="gap-2" onClick={() => setPairing(true)} disabled={pairing || paired || !address.trim()}>
          {pairing ? (
            <>
              <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
              {strings.settings.pairing}
            </>
          ) : paired ? (
            <>
              <Check className="h-4 w-4" aria-hidden="true" />
              {strings.settings.paired}
            </>
          ) : (
            <>
              <RefreshCw className="h-4 w-4" aria-hidden="true" />
              {strings.settings.pair}
            </>
          )}
        </Button>
      </section>
    </AdminPageLayout>
  );
}
