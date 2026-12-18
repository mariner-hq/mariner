import { Link } from "@tanstack/react-router";
import { AlertTriangle } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type Collision = components["schemas"]["ScanCollisionResponse"];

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
      {items.length === 0 ? (
        <p className="rounded-xl border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant">
          {strings.admin.healthReal.collisionsEmpty}
        </p>
      ) : (
        <ul className="space-y-2">
          {items.map((item) => {
            const show = item.show_title ?? strings.admin.healthReal.collisionShowUnknown;
            const slot = strings.admin.healthReal.collisionSlot(
              item.season_number ?? null,
              item.episode_number,
            );
            return (
              <li
                key={`${item.winner_item_id}:${item.loser_path}`}
                className="rounded-xl border border-outline-variant/30 bg-surface-container p-4"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <AlertTriangle className="h-4 w-4 text-error" aria-hidden="true" />
                  <p className="text-sm font-medium text-on-surface">
                    {show} · {slot}
                  </p>
                  <Link
                    to="/item/$id"
                    params={{ id: item.winner_item_id }}
                    className="text-xs text-accent-sea-glass hover:underline"
                  >
                    {strings.admin.healthReal.collisionOpenItem}
                  </Link>
                </div>
                <dl className="mt-3 space-y-1 text-xs">
                  <div className="flex flex-wrap gap-2">
                    <dt className="text-on-surface-variant">{strings.admin.healthReal.collisionWinner}</dt>
                    <dd dir="ltr" className="min-w-0 break-all font-mono text-on-surface">
                      {item.winner_path}
                    </dd>
                  </div>
                  <div className="flex flex-wrap gap-2">
                    <dt className="text-on-surface-variant">{strings.admin.healthReal.collisionLoser}</dt>
                    <dd dir="ltr" className="min-w-0 break-all font-mono text-on-surface">
                      {item.loser_path}
                    </dd>
                  </div>
                </dl>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
