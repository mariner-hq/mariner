import { ArtImage } from "@/components/ui/ArtImage";
import { cn } from "@/lib/utils";

/** Small poster for a provider request; manual requests render the neutral
 *  film-glyph fallback. */
export function RequestThumb({
  src,
  title,
  className,
}: {
  src: string | null | undefined;
  title: string;
  className?: string;
}) {
  return (
    <ArtImage
      src={src}
      alt={title}
      className={cn("h-16 w-11 shrink-0 rounded object-cover", className)}
    />
  );
}
