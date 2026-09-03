import { ArtImage } from "@/components/ui/ArtImage";
import { cn } from "@/lib/utils";

export interface AvatarProps {
  /** Photo URL; when missing/errored the initials fallback renders. */
  src?: string | null;
  /** Name used for the initials fallback and the accessible label. */
  name: string;
  size?: "sm" | "md" | "lg" | "xl";
  className?: string;
}

const SIZES = {
  sm: "h-8 w-8 text-xs",
  md: "h-10 w-10 text-sm",
  lg: "h-14 w-14 text-lg",
  xl: "h-24 w-24 text-3xl",
} as const;

/** Photo-first circular avatar with initials fallback (§9/§7). The container
 *  carries one accessible name in every state — the initials and image are
 *  presentational (role="img" makes children presentational). */
export function Avatar({ src, name, size = "md", className }: AvatarProps) {
  const initials = name
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((part) => part[0].toUpperCase())
    .join("");

  return (
    <span
      role="img"
      aria-label={name}
      className={cn(
        "relative inline-flex shrink-0 items-center justify-center overflow-hidden rounded-full border border-outline-variant bg-surface-container-high text-on-surface-variant",
        SIZES[size],
        className,
      )}
    >
      {src ? (
        <ArtImage
          src={src}
          alt=""
          className="h-full w-full object-cover"
          fallback={
            <span aria-hidden="true" className="font-medium">
              {initials}
            </span>
          }
        />
      ) : (
        <span aria-hidden="true" className="font-medium">
          {initials}
        </span>
      )}
    </span>
  );
}
