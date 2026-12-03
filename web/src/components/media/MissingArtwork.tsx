import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { cn } from "@/lib/utils";

export interface MissingArtworkProps {
  className?: string;
}

/** Artwork fallback: the Mariner mark centered on the surface gradient. Decorative — the
 *  title renders beside/below the frame, so it is hidden from the a11y tree. */
export function MissingArtwork({ className }: MissingArtworkProps) {
  return (
    <div
      aria-hidden="true"
      className={cn(
        "flex items-center justify-center bg-gradient-to-b from-surface-container-high to-surface-container",
        className,
      )}
    >
      <MarinerMark className="h-1/2 w-1/2" />
    </div>
  );
}
