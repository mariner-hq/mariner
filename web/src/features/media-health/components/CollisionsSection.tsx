import { Link } from "@tanstack/react-router";
import { AlertTriangle } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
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

type Collision = components["schemas"]["ScanCollisionResponse"];

function splitPath(path: string): { directory: string; fileName: string } {
  const separator = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (separator < 0) return { directory: "", fileName: path };
  return { directory: path.slice(0, separator), fileName: path.slice(separator + 1) };
}

function CollisionPath({ path }: { path: string }) {
  const { directory, fileName } = splitPath(path);
  return (
    <span dir="ltr" className="block min-w-0" title={path}>
      <span className="block truncate font-mono text-xs font-medium text-on-surface">
        {fileName}
      </span>
      {directory && (
        <span className="block truncate font-mono text-[11px] text-on-surface-variant">
          {directory}
        </span>
      )}
    </span>
  );
}

export function CollisionsSection({
  items,
  count,
  truncated,
}: {
  items: readonly Collision[];
  count: number;
  truncated: boolean;
}) {
  return (
    <section aria-label={strings.admin.healthReal.collisions} className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-headline-md font-headline-md text-on-surface">
          {strings.admin.healthReal.collisions}
        </h2>
        <Badge variant="muted">{count}</Badge>
      </div>
      <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.collisionsBody}</p>
      {truncated && (
        <p className="text-xs text-on-surface-variant">
          {strings.admin.healthReal.collisionsTruncated(items.length, count)}
        </p>
      )}
      <Table className="min-w-[62rem] table-fixed">
        <TableHeader>
          <TableRow>
            <TableHead className="w-[18%]">{strings.admin.healthReal.table.show}</TableHead>
            <TableHead className="w-[17%]">{strings.admin.healthReal.table.slot}</TableHead>
            <TableHead className="w-[26%]">{strings.admin.healthReal.collisionWinner}</TableHead>
            <TableHead className="w-[26%]">{strings.admin.healthReal.collisionLoser}</TableHead>
            <TableHead className="w-[13%] text-end">{strings.admin.healthReal.table.actions}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {items.length === 0 ? (
            <TableRow>
              <TableCell colSpan={5} className="text-center text-on-surface-variant">
                {strings.admin.healthReal.collisionsEmpty}
              </TableCell>
            </TableRow>
          ) : (
            items.map((item) => {
              const show = item.show_title ?? strings.admin.healthReal.collisionShowUnknown;
              const slot = strings.admin.healthReal.collisionSlot(
                item.season_number ?? null,
                item.episode_number,
              );
              return (
                <TableRow key={`${item.winner_item_id}:${item.loser_path}`}>
                  <TableCell>
                    <span className="flex min-w-0 items-center gap-2">
                      <AlertTriangle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
                      <span className="block min-w-0 truncate font-medium text-on-surface" title={show}>
                        {show}
                      </span>
                    </span>
                  </TableCell>
                  <TableCell className="whitespace-nowrap text-on-surface-variant">{slot}</TableCell>
                  <TableCell>
                    <CollisionPath path={item.winner_path} />
                  </TableCell>
                  <TableCell>
                    <CollisionPath path={item.loser_path} />
                  </TableCell>
                  <TableCell className="text-end">
                    <Link
                      to="/item/$id"
                      params={{ id: item.winner_item_id }}
                      className="whitespace-nowrap text-xs font-medium text-accent-sea-glass hover:underline"
                    >
                      {strings.admin.healthReal.collisionOpenItem}
                    </Link>
                  </TableCell>
                </TableRow>
              );
            })
          )}
        </TableBody>
      </Table>
    </section>
  );
}
