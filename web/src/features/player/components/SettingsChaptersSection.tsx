import { Check } from "lucide-react";
import { usePlayerPosition } from "@/features/player/hooks/use-player";
import { activeChapterIndex, type Chapter } from "@/features/player/lib/chapters";
import { formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

export interface SettingsChaptersSectionProps {
  chapters: Chapter[];
  onSelect: (startSeconds: number) => void;
}

/** The chapters tab: the item's embedded chapters with their start time and
 *  title, the current one highlighted, click to jump. Subscribes to the
 *  position context itself so the memoized chrome stays out of the 4 Hz path. */
export function SettingsChaptersSection({ chapters, onSelect }: SettingsChaptersSectionProps) {
  const { position } = usePlayerPosition();
  const active = activeChapterIndex(chapters, position);

  return (
    <section aria-label={strings.player.chapters}>
      <ul className="space-y-1">
        {chapters.map((chapter, index) => {
          const selected = index === active;
          return (
            <li key={chapter.id}>
              <button
                type="button"
                aria-current={selected ? "true" : undefined}
                onClick={() => onSelect(chapter.startSeconds)}
                className={cn(
                  "flex w-full items-center justify-between gap-3 rounded-lg px-3 py-2.5 text-left transition-colors",
                  selected
                    ? "bg-secondary-container text-on-secondary-container"
                    : "text-on-surface hover:bg-surface-container",
                )}
              >
                <span className="min-w-0 flex-1 truncate text-sm font-medium">
                  {chapter.title ?? strings.player.chapterNumber(index + 1)}
                </span>
                <span className="shrink-0 text-xs text-on-surface-variant">
                  {formatTime(chapter.startSeconds)}
                </span>
                {selected && <Check className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />}
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
