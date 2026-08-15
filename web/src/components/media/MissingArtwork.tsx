import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { cn } from "@/lib/utils";

export interface MissingArtworkProps {
  /** Frame sizing/aspect classes — e.g. `h-full w-full` inside the 2:3
   *  poster frame, or `h-14 w-10` for a compact list-row thumb. */
  className?: string;
}

/** Artwork fallback for items and shows without a poster: the Mariner mark
 *  centered on the surface gradient. Shared by the movie and TV grids so a
 *  missing poster reads as a deliberate empty-state card, never a broken
 *  glyph. Decorative — hidden from the a11y tree, since the title renders
 *  beside/below the frame. */
export function MissingArtwork({ className }: MissingArtworkProps) {
  return (
    <div
      aria-hidden="true"
      className={cn(
        "flex items-center justify-center bg-gradient-to-b from-surface-container-high to-surface-container",
        className,
      )}
    >
      <MarinerLogo className="h-1/2 w-1/2" />
    </div>
  );
}
