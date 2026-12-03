import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { strings } from "@/lib/strings";

export interface ConfirmDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  confirmLabel: string;
  busyLabel: string;
  busy: boolean;
  /** Only needed when the action can fail — a best-effort confirm omits it. */
  error?: boolean;
  errorMessage?: string;
  onConfirm: () => void;
}

/** Confirm-then-act dialog for destructive actions: title/description, an
 *  inline failure note, and cancel + busy-aware destructive confirm. */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  confirmLabel,
  busyLabel,
  busy,
  error = false,
  errorMessage,
  onConfirm,
}: ConfirmDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={title} description={description}>
      <div className="space-y-4">
        {error && (
          <p role="alert" className="text-sm text-error">
            {errorMessage}
          </p>
        )}
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={onConfirm} disabled={busy}>
            {busy ? busyLabel : confirmLabel}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
