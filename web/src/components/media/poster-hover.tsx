/* eslint-disable react-refresh/only-export-components -- useSetPosterHover and
   PosterHoverProvider share one context; splitting them would split the unit
   (same precedent as popover.tsx / shell-nav.tsx). */
import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { cn } from "@/lib/utils";

/** Stable setter consumed by the cards — it never changes identity, so a
 *  hover re-renders the ambient layer but not every card on the page. */
const PosterHoverSetterContext = createContext<(src: string | null) => void>(() => {});

/** Report the art under the cursor. No-op outside the provider so cards
 *  render standalone (tests, previews). */
export function useSetPosterHover(): (src: string | null) => void {
  return useContext(PosterHoverSetterContext);
}

/** 1×1 transparent GIF — the "no art" src so the layer can stay mounted and
 *  fade opacity instead of popping in/out. */
const TRANSPARENT_PIXEL = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

/** Blurred, low-opacity projection of the hovered poster onto the top of the
 *  background — the backdrop echoes the artwork's colors instead of competing
 *  with it. Decorative: hidden from assistive tech, non-interactive. */
function PosterAmbient({ src }: { src: string | null }) {
  const [errored, setErrored] = useState(false);
  // A failed art URL must not stick: when the hovered poster changes, allow
  // the new art to try again (decorative layer — a broken glyph would leak
  // into the wash at 15% opacity otherwise).
  useEffect(() => setErrored(false), [src]);
  const effectiveSrc = errored ? TRANSPARENT_PIXEL : (src ?? TRANSPARENT_PIXEL);
  return (
    <div aria-hidden="true" className="pointer-events-none fixed inset-x-0 top-0 -z-10 h-105 overflow-hidden">
      <img
        src={effectiveSrc}
        alt=""
        loading="lazy"
        onError={() => setErrored(true)}
        className={cn(
          "h-full w-full scale-110 object-cover blur-3xl transition-opacity duration-300",
          src ? "opacity-15" : "opacity-0",
        )}
      />
      <div className="absolute inset-x-0 bottom-0 h-40 bg-linear-to-b from-transparent to-background" />
    </div>
  );
}

/** Provides the poster-hover state and renders the ambient layer. `children`
 *  is passed through unchanged, so a hover re-renders only this layer — the
 *  shell subtree stays put. */
export function PosterHoverProvider({ children }: { children: ReactNode }) {
  const [hoveredSrc, setHoveredSrc] = useState<string | null>(null);
  return (
    <PosterHoverSetterContext.Provider value={setHoveredSrc}>
      {children}
      <PosterAmbient src={hoveredSrc} />
    </PosterHoverSetterContext.Provider>
  );
}
