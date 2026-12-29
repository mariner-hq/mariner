import { useContext, useState, type ImgHTMLAttributes, type ReactNode } from "react";
import { ArtSourceContext } from "./art-source";
import { Film } from "lucide-react";
import { cn } from "@/lib/utils";

export interface ArtImageProps extends Omit<ImgHTMLAttributes<HTMLImageElement>, "src" | "alt" | "onError"> {
  src: string | null | undefined;
  alt: string;
  /** Prefer a smaller rendition when the surrounding shell provides one. */
  thumbnail?: boolean;
  /** Rendered when `src` is missing or fails to load; defaults to a film-glyph tile. */
  fallback?: ReactNode;
}

/** Art URLs are allow-listed at render so a hostile provider response can't reach a future sink
 *  (CSS `url()`, a download button, open-in-new) as a `javascript:` or non-image `data:` URL. */
const ALLOWED_ART_SCHEMES = ["http:", "https:", "data:image/", "blob:"] as const;

function isAllowedArtSrc(src: string): boolean {
  // Server-relative and `./` paths (self-hosted art) are fine.
  if (src.startsWith("/") || src.startsWith("./")) return true;
  const lower = src.toLowerCase();
  return ALLOWED_ART_SCHEMES.some((scheme) => lower.startsWith(scheme));
}

function ArtImageInner({
  src,
  thumbnailSrc,
  alt,
  fallback,
  className,
  loading = "lazy",
  decoding = "async",
  ...rest
}: Omit<ArtImageProps, "thumbnail"> & { thumbnailSrc?: string }) {
  const [failed, setFailed] = useState(false);
  const [useOriginal, setUseOriginal] = useState(false);

  // Sticky failure by design: a failed load shows the fallback for the lifetime of this
  // `src`, and the keyed remount keeps that state from leaking across items.
  // A scheme-disallowed src renders the same fallback.
  if (!src || failed || !isAllowedArtSrc(src)) {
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
  const small = !useOriginal && thumbnailSrc && thumbnailSrc !== src && isAllowedArtSrc(thumbnailSrc);
  return (
    <img
      src={small ? thumbnailSrc : src}
      alt={alt}
      loading={loading}
      decoding={decoding}
      onError={() => small ? setUseOriginal(true) : setFailed(true)}
      className={className}
      {...rest}
    />
  );
}

/** Artwork image that degrades to a fallback frame instead of a broken-image glyph. */
export function ArtImage({ thumbnail, ...props }: ArtImageProps) {
  const resolve = useContext(ArtSourceContext);
  const src = props.src ? resolve(props.src) : props.src;
  const thumbnailSrc = thumbnail && props.src ? resolve(props.src, true) : undefined;
  return <ArtImageInner key={src ?? "missing"} {...props} src={src} thumbnailSrc={thumbnailSrc} />;
}
