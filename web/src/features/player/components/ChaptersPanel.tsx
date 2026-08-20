import { memo, useRef } from "react";
import { X } from "lucide-react";
import { useModalFocus } from "@/hooks/use-modal-focus";
import { TRICKPLAY_INTERVAL_SECONDS, trickplayFrameUrl } from "@/lib/art";
import { ArtImage } from "@/components/ui/ArtImage";
import { formatTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** A chapter marker in the seek preview (chapter title + start time). */
export interface Chapter {
  id: string;
  title: string;
  /** Start time in seconds. */
  time: number;
}

export interface ChaptersPanelProps {
  open: boolean;
  onClose: () => void;
  chapters: Chapter[];
  previewSeed: string;
  activeChapterId: string | null;
  onSelect: (chapter: Chapter) => void;
}

/** Chapter jump list — thumbnail + time per chapter (07 chapter list). */
export const ChaptersPanel = memo(function ChaptersPanel({ open, onClose, chapters, previewSeed, activeChapterId, onSelect }: ChaptersPanelProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  useModalFocus(open, panelRef, onClose);

  if (!open) return null;

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label={strings.player.chapters}
      tabIndex={-1}
      className="fixed inset-y-0 right-0 z-40 flex w-96 max-w-full flex-col border-l border-outline-variant bg-surface-container-high shadow-2xl focus:outline-none"
    >
      <div className="flex items-center justify-between border-b border-outline-variant/40 px-4 py-3">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.player.chapters}</h2>
        <button
          type="button"
          aria-label={strings.player.close}
          onClick={onClose}
          className="rounded-full p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <X className="h-5 w-5" />
        </button>
      </div>
      <ul className="flex-1 space-y-1 overflow-y-auto p-3">
        {chapters.map((chapter, index) => {
          const active = chapter.id === activeChapterId;
          return (
            <li key={chapter.id}>
              <button
                type="button"
                onClick={() => onSelect(chapter)}
                className={cn(
                  "flex w-full items-center gap-3 rounded-lg p-2 text-left transition-colors",
                  active ? "bg-secondary-container/60" : "hover:bg-surface-container",
                )}
              >
                <ArtImage
                  src={trickplayFrameUrl(previewSeed, Math.floor(chapter.time / TRICKPLAY_INTERVAL_SECONDS))}
                  alt=""
                  className="h-12 w-20 shrink-0 rounded-md border border-outline-variant/30 object-cover"
                />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm font-medium text-on-surface">{chapter.title}</span>
                  <span className="block text-xs text-on-surface-variant">{strings.player.chapter(index + 1)}</span>
                </span>
                <span className="text-numeral-data text-on-surface-variant">{formatTime(chapter.time)}</span>
              </button>
            </li>
          );
        })}
      </ul>
    </div>
  );
});
