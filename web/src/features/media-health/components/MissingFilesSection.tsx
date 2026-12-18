import { Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/Table";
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
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.admin.healthReal.table.item}</TableHead>
            <TableHead>{strings.admin.healthReal.table.path}</TableHead>
            <TableHead className="text-end">{strings.admin.healthReal.table.actions}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {items.length === 0 ? (
            <TableRow>
              <TableCell colSpan={3} className="text-center text-on-surface-variant">
                {strings.admin.healthReal.empty}
              </TableCell>
            </TableRow>
          ) : (
            items.map((item) => (
              <TableRow key={item.id}>
                <TableCell>
                  <span
                    className="block max-w-[22rem] truncate font-medium text-on-surface"
                    title={item.title ?? item.path}
                  >
                    {item.title ?? <bdi dir="ltr">{item.path}</bdi>}
                  </span>
                </TableCell>
                <TableCell>
                  <span
                    dir="ltr"
                    className="block max-w-[30rem] truncate text-xs text-on-surface-variant"
                    title={item.path}
                  >
                    {item.path}
                  </span>
                </TableCell>
                <TableCell className="text-end">
                  <Button
                    variant="outline"
                    size="sm"
                    className="gap-1.5"
                    disabled={busy}
                    onClick={() => onRemove(item.id)}
                  >
                    <Trash2 className="h-4 w-4" aria-hidden="true" />
                    {strings.admin.healthReal.remove}
                  </Button>
                </TableCell>
              </TableRow>
            ))
          )}
        </TableBody>
      </Table>
    </section>
  );
}
