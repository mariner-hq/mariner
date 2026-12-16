import { Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type HealthItem = components["schemas"]["HealthItemResponse"];

export function MissingFilesSection({
  items,
  count,
  busy,
  error,
  onRemove,
}: {
  items: readonly HealthItem[];
  count: number;
  busy: boolean;
  error: string | null;
  onRemove: (id: string) => void;
}) {
  return (
    <section aria-label={strings.admin.healthReal.missing} className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-headline-md font-headline-md text-on-surface">
          {strings.admin.healthReal.missing}
        </h2>
        <Badge variant="muted">{count}</Badge>
      </div>
      <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.missingBody}</p>
      {error && (
        <p role="alert" className="text-sm text-error">
          {error}
        </p>
      )}
      {items.length === 0 ? (
        <p className="rounded-xl border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant">
          {strings.admin.healthReal.empty}
        </p>
      ) : (
        <ul className="space-y-2">
          {items.map((item) => (
            <li
              key={item.id}
              className="flex items-center justify-between gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-4"
            >
              <div className="min-w-0">
                <p className="truncate text-sm font-medium text-on-surface">
                  {item.title ?? <bdi dir="ltr">{item.path}</bdi>}
                </p>
                <p dir="ltr" className="truncate text-xs text-on-surface-variant">{item.path}</p>
              </div>
              <Button
                variant="outline"
                size="sm"
                className="shrink-0 gap-1.5"
                disabled={busy}
                onClick={() => onRemove(item.id)}
              >
                <Trash2 className="h-4 w-4" aria-hidden="true" />
                {strings.admin.healthReal.remove}
              </Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
