import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { strings } from "@/lib/strings";

export type AutoMatchMode = "selected" | "all";

export function AutoMatchConfirmDialog({
  mode,
  count,
  busy,
  error,
  onClose,
  onConfirm,
}: {
  mode: AutoMatchMode | null;
  count: number;
  busy: boolean;
  error: string | null;
  onClose: () => void;
  onConfirm: () => void;
}) {
  if (mode === null) return null;

  const title =
    mode === "selected"
      ? strings.admin.healthReal.autoMatch.selectedTitle
      : strings.admin.healthReal.autoMatch.allTitle;
  const body =
    mode === "selected"
      ? strings.admin.healthReal.autoMatch.selectedBody(count)
      : strings.admin.healthReal.autoMatch.allBody(count);

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={title} description={body}>
      <div className="space-y-4">
        <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.autoMatch.caution}</p>
        {error && (
          <p role="alert" className="text-sm text-error">
            {error}
          </p>
        )}
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {strings.common.cancel}
          </Button>
          <Button variant="accent" onClick={onConfirm} disabled={busy || count === 0}>
            {busy ? strings.admin.healthReal.autoMatch.starting : strings.admin.healthReal.autoMatch.confirm}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
