import { Sparkles, Wand2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";

export function BulkActionBar({
  selectedCount,
  busy,
  onClear,
  onAutoMatchSelected,
  onApplyMatches,
}: {
  selectedCount: number;
  busy: boolean;
  onClear: () => void;
  onAutoMatchSelected: () => void;
  onApplyMatches: () => void;
}) {
  if (selectedCount === 0) return null;

  return (
    <div
      className="flex flex-wrap items-center gap-2 rounded-xl border border-accent-sea-glass/30 bg-accent-sea-glass/5 px-3 py-2"
      aria-live="polite"
    >
      <span className="text-sm font-medium text-on-surface">
        {strings.admin.healthReal.bulk.selected(selectedCount)}
      </span>
      <div className="ms-auto flex flex-wrap items-center gap-2">
        <Button variant="outline" size="sm" className="gap-1.5" disabled={busy} onClick={onAutoMatchSelected}>
          <Wand2 className="h-3.5 w-3.5" aria-hidden="true" />
          {strings.admin.healthReal.bulk.autoMatchSelected}
        </Button>
        <Button variant="accent" size="sm" className="gap-1.5" disabled={busy} onClick={onApplyMatches}>
          <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
          {strings.admin.healthReal.bulk.applyMatches}
        </Button>
        <Button variant="ghost" size="sm" disabled={busy} onClick={onClear}>
          {strings.admin.healthReal.bulk.clear}
        </Button>
      </div>
    </div>
  );
}
