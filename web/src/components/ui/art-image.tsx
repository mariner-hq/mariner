import { useState, type ImgHTMLAttributes, type ReactNode } from "react";
import { Film } from "lucide-react";
import { cn } from "@/lib/utils";

export interface ArtImageProps extends Omit<ImgHTMLAttributes<HTMLImageElement>, "src" | "alt" | "onError"> {
  src: string | null | undefined;
  alt: string;
  /** Rendered when `src` is missing or fails to load. When omitted, a muted
   *  film-glyph tile fills the space (sized by `className`). */
  fallback?: ReactNode;
}

function ArtImageInner({
  src,
  alt,
  fallback,
  className,
  loading = "lazy",
  decoding = "async",
  ...rest
}: ArtImageProps) {
  const [failed, setFailed] = useState(false);

  // Sticky-failure tradeoff (documented, deliberate): a failed load shows the
  // fallback for the lifetime of this `src` value. Re-attempting on viewport
  // re-entry is a post-swap option if transient failures are observed; the
  // keyed remount already guarantees the fallback never leaks across items.
  if (!src || failed) {
    return (
      fallback ?? (
        <div
          aria-hidden="true"
          className={cn("flex items-center justify-center bg-surface-container text-outline-variant/60", className)}
        >
          <Film className="h-6 w-6" />
        </div>
      )
    );
  }
  return (
    <img
      src={src}
      alt={alt}
      loading={loading}
      decoding={decoding}
      onError={() => setFailed(true)}
      className={className}
      {...rest}
    />
  );
}

/** Artwork image with graceful degradation (design-system.md §5/§13): lazy
 *  decoding by default, and a fallback frame instead of a broken-image glyph
 *  when the URL is missing or fails to load. Heroes pass `loading="eager"` for
 *  LCP. Keyed by `src` so a failed state never leaks across items. */
export function ArtImage(props: ArtImageProps) {
  return <ArtImageInner key={props.src ?? "missing"} {...props} />;
}
