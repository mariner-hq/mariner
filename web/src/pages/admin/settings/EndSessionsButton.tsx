import { useState } from "react";
import { LogOut } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { useRevokeAllSessions } from "@/hooks/use-sessions";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

/** The Session card's danger zone — force-logout every other signed-in
 *  device; the caller's own session survives server-side, so the admin is never
 *  locked out of the settings they are editing. */
export function EndSessionsButton() {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const revokeAll = useRevokeAllSessions();

  return (
    <div className="border-t border-outline-variant/30 pt-5">
      <Button variant="destructive" className="gap-2" onClick={() => setOpen(true)}>
        <LogOut className="h-4 w-4" aria-hidden="true" />
        {strings.settings.endAllSessions}
      </Button>
      <p className="mt-2 text-xs text-on-surface-variant">{strings.settings.endAllSessionsHint}</p>

      <Dialog
        open={open}
        onOpenChange={(next) => {
          if (!next) {
            setOpen(false);
            setError(null);
          }
        }}
        title={strings.settings.endAllSessionsTitle}
        description={strings.settings.endAllSessionsBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setOpen(false)}>
            {strings.common.cancel}
          </Button>
          <Button
            variant="destructive"
            disabled={revokeAll.isPending}
            onClick={() => {
              setError(null);
              revokeAll.mutate(undefined, {
                onSuccess: () => setOpen(false),
                onError: (err) => setError(isApiError(err) ? apiErrorMessage(err) : strings.common.unknownError),
              });
            }}
          >
            {revokeAll.isPending ? strings.settings.endingAllSessions : strings.settings.endAllSessions}
          </Button>
        </div>
        {error !== null && (
          <p role="alert" className="text-sm text-error">
            {error}
          </p>
        )}
      </Dialog>
    </div>
  );
}
