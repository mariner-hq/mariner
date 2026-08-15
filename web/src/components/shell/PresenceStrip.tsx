import { Avatar } from "@/components/ui/Avatar";
import type { PresenceEntry } from "@/hooks/use-activity";
import { ART_BASE_URL } from "@/lib/constants";
import { strings } from "@/lib/strings";

/** "Watching now" avatar strip on the home screen (09 presence). */
export function PresenceStrip({ entries }: { entries: PresenceEntry[] }) {
  return (
    <div className="flex items-center gap-3">
      <span className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.presence.watchingNow}</span>
      <div className="flex items-center gap-2">
        {entries.map((entry) => (
          <span key={entry.id} className="group flex items-center gap-2">
            <span className="relative">
              <Avatar
                name={entry.name}
                src={`${ART_BASE_URL}/${entry.seed}/96/96`}
                size="md"
                presence="online"
              />
              <span className="pointer-events-none absolute left-1/2 top-full z-20 mt-2 hidden -translate-x-1/2 whitespace-nowrap rounded-lg border border-outline-variant bg-surface-container-high px-3 py-1.5 text-xs text-on-surface shadow-xl group-hover:block">
                {strings.presence.activityLine(entry.name, entry.activity)}
              </span>
            </span>
            <span className="hidden text-sm text-on-surface-variant lg:inline">{entry.name}</span>
            {/* Screen readers get the activity text even though the hover
                tooltip is pointer-only. */}
            <span className="sr-only">{strings.presence.activityLine(entry.name, entry.activity)}</span>
          </span>
        ))}
      </div>
    </div>
  );
}
