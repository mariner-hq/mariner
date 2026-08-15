import { CloudDownload, Heart, PlayCircle, ScanSearch, Share2, Sparkles } from "lucide-react";
import type { ActivityEntry } from "@/hooks/use-activity";
import { formatRelativeTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

const KIND_ICON = {
  playback: PlayCircle,
  scan: ScanSearch,
  download: CloudDownload,
  favorite: Heart,
  enrich: Sparkles,
  share: Share2,
} as const;

export interface ActivityListProps {
  entries: ActivityEntry[];
  onMarkRead?: () => void;
  showHeader?: boolean;
  className?: string;
}

/** Activity feed list — icon, title, detail, relative time (09). Shared by
 *  the feed page and the top-bar bell dropdown. */
export function ActivityList({ entries, onMarkRead, showHeader = true, className }: ActivityListProps) {
  return (
    <div className={cn("flex flex-col", className)}>
      {showHeader && (
        <div className="flex items-center justify-between border-b border-outline-variant/30 px-4 py-3">
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.activity.title}</h2>
          {onMarkRead && (
            <button
              type="button"
              onClick={onMarkRead}
              className="text-label-md text-accent-sea-glass transition-colors hover:text-accent-sea-glass/80"
            >
              {strings.activity.markAllRead}
            </button>
          )}
        </div>
      )}
      <ul className="divide-y divide-outline-variant/20">
        {entries.map((entry) => {
          const Icon = KIND_ICON[entry.kind];
          return (
            <li key={entry.id} className="flex items-start gap-3 px-4 py-3">
              <span
                className={cn(
                  "mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-full",
                  entry.unread ? "bg-accent-sea-glass/15 text-accent-sea-glass" : "bg-surface-container text-on-surface-variant",
                )}
              >
                <Icon className="h-4 w-4" aria-hidden="true" />
              </span>
              <span className="min-w-0 flex-1">
                <span className="flex items-center gap-2">
                  <span className="truncate text-sm font-medium text-on-surface">{entry.title}</span>
                  {entry.unread && <span role="img" aria-label={strings.activity.unread} className="h-2 w-2 shrink-0 rounded-full bg-accent-sea-glass" />}
                </span>
                {entry.detail && <span className="mt-0.5 block text-xs text-on-surface-variant">{entry.detail}</span>}
                <span className="mt-0.5 block text-label-md text-on-surface-variant/70">
                  {entry.time === 0 ? strings.activity.now : formatRelativeTime(entry.time)}
                </span>
              </span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
