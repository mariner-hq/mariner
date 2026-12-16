import { useEffect, useRef, type ChangeEvent } from "react";
import { Wrench } from "lucide-react";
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
import { bucketLabel, displayTitle, rowKey, rowTypeLabel, type PendingRow } from "../lib/media-health";

function PageCheckbox({
  checked,
  indeterminate,
  onChange,
  label,
}: {
  checked: boolean;
  indeterminate: boolean;
  onChange: (event: ChangeEvent<HTMLInputElement>) => void;
  label: string;
}) {
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = indeterminate;
  }, [indeterminate]);
  return (
    <input
      ref={ref}
      type="checkbox"
      checked={checked}
      onChange={onChange}
      aria-label={label}
      className="h-4 w-4 accent-accent-sea-glass"
    />
  );
}

export function PendingTable({
  rows,
  selected,
  onToggle,
  onTogglePage,
  onFix,
  page,
  totalPages,
  onPrevious,
  onNext,
  emptyLabel = strings.admin.healthReal.empty,
}: {
  rows: readonly PendingRow[];
  selected: ReadonlySet<string>;
  onToggle: (row: PendingRow) => void;
  onTogglePage: (select: boolean) => void;
  onFix: (row: PendingRow) => void;
  page: number;
  totalPages: number;
  onPrevious: () => void;
  onNext: () => void;
  emptyLabel?: string;
}) {
  const allSelected = rows.length > 0 && rows.every((row) => selected.has(rowKey(row)));
  const someSelected = rows.some((row) => selected.has(rowKey(row))) && !allSelected;

  return (
    <div className="space-y-3">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead className="w-10">
              <PageCheckbox
                checked={allSelected}
                indeterminate={someSelected}
                onChange={(event) => onTogglePage(event.target.checked)}
                label={strings.admin.healthReal.table.selectPage}
              />
            </TableHead>
            <TableHead>{strings.admin.healthReal.table.item}</TableHead>
            <TableHead>{strings.admin.healthReal.table.path}</TableHead>
            <TableHead>{strings.admin.healthReal.table.library}</TableHead>
            <TableHead>{strings.admin.healthReal.table.type}</TableHead>
            <TableHead>{strings.admin.healthReal.table.reason}</TableHead>
            <TableHead>{strings.admin.healthReal.table.actions}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.length === 0 ? (
            <TableRow>
              <TableCell colSpan={7} className="text-center text-on-surface-variant">
                {emptyLabel}
              </TableCell>
            </TableRow>
          ) : (
            rows.map((row) => {
              const key = rowKey(row);
              return (
                <TableRow key={key}>
                  <TableCell>
                    <input
                      type="checkbox"
                      checked={selected.has(key)}
                      onChange={() => onToggle(row)}
                      aria-label={displayTitle(row)}
                      className="h-4 w-4 accent-accent-sea-glass"
                    />
                  </TableCell>
                  <TableCell>
                    <span className="block max-w-[22rem] truncate font-medium text-on-surface" title={displayTitle(row)}>
                      {displayTitle(row)}
                    </span>
                  </TableCell>
                  <TableCell>
                    <span className="block max-w-[26rem] truncate text-xs text-on-surface-variant" dir="ltr" title={row.path ?? ""}>
                      {row.path ?? strings.common.none}
                    </span>
                  </TableCell>
                  <TableCell className="text-sm">{row.library_name}</TableCell>
                  <TableCell>
                    <Badge variant="outline">{rowTypeLabel(row)}</Badge>
                  </TableCell>
                  <TableCell>
                    <div className="flex flex-col gap-1">
                      <Badge variant="muted">{bucketLabel(row.bucket)}</Badge>
                      {row.reason && (
                        <span className="max-w-[20rem] truncate text-xs text-on-surface-variant" title={row.reason}>
                          {row.reason}
                        </span>
                      )}
                    </div>
                  </TableCell>
                  <TableCell>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="gap-1"
                      onClick={() => onFix(row)}
                    >
                      <Wrench className="h-3.5 w-3.5" aria-hidden="true" />
                      {strings.admin.healthReal.fixMetadata}
                    </Button>
                  </TableCell>
                </TableRow>
              );
            })
          )}
        </TableBody>
      </Table>

      {totalPages > 1 && (
        <div className="flex items-center justify-between gap-2">
          <Button variant="outline" size="sm" disabled={page <= 1} onClick={onPrevious}>
            {strings.admin.healthReal.prevPage}
          </Button>
          <span className="text-label-md text-on-surface-variant">
            {strings.admin.healthReal.pageLabel(page, totalPages)}
          </span>
          <Button variant="outline" size="sm" disabled={page >= totalPages} onClick={onNext}>
            {strings.admin.healthReal.nextPage}
          </Button>
        </div>
      )}
    </div>
  );
}
