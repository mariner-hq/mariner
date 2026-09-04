/* eslint-disable react-refresh/only-export-components -- the hooks and the
   provider share one context; splitting them would split the unit (same
   precedent as popover.tsx / shell-nav.tsx). */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { cn } from "@/lib/utils";

/** Stable setter consumed by the cards — it never changes identity, so a
 *  hover re-renders the ambient layer but not every card on the page. */
const PosterHoverSetterContext = createContext<(src: string | null) => void>(() => {});

/** Pins the ambient layer to one poster (detail pages own their backdrop).
 *  No-op outside the provider. */
const PosterPinContext = createContext<(src: string | null) => void>(() => {});

/** Registers the page's default poster (the first item with valid art).
 *  `undefined` outside the provider so usePosterDefault can skip the work. */
const PosterDefaultSetterContext = createContext<((src: string | null) => void) | undefined>(undefined);

/** Report the art under the cursor. No-op outside the provider so cards
 *  render standalone (tests, previews). */
export function useSetPosterHover(): (src: string | null) => void {
  return useContext(PosterHoverSetterContext);
}

/** Pin the ambient wash to a fixed poster (item/show/season pages). While
 *  pinned, card hovers are ignored — the detail page's own art always wins. */
export function usePosterPin(): (src: string | null) => void {
  return useContext(PosterPinContext);
}

/** Register the page's default poster — the ambient layer falls back to it
 *  when nothing is pinned or hovered (grids stay alive until every item
 *  lacks art). No-op outside the provider: with no ambient layer there is
 *  nothing to project onto.
 *
 *  A `null` src (the page has nothing to show — still loading, empty list)
 *  is deliberately a NO-OP: the wash keeps echoing the last registered art
 *  instead of being yanked away. Empty-state pages that never call this
 *  hook (genres, collections) already behave that way; list pages must not
 *  clear the wash just because their list happens to be empty. */
export function usePosterDefault(src: string | null): void {
  const setDefault = useContext(PosterDefaultSetterContext);
  useEffect(() => {
    if (!setDefault || !src) return;
    setDefault(src);
  }, [src, setDefault]);
}

/** 1×1 transparent GIF — the "no art" src so the layer can stay mounted and
 *  fade opacity instead of popping in/out. */
const TRANSPARENT_PIXEL = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

/** Blurred, low-opacity projection of the pinned/hovered poster onto the top
 *  of the background — the backdrop echoes the artwork's colors instead of
 *  competing with it. Decorative: hidden from assistive tech, non-interactive. */
function PosterAmbient({ src }: { src: string | null }) {
  const [errored, setErrored] = useState(false);
  // A failed art URL must not stick: when the poster changes, allow the new
  // art to try again (decorative layer — a broken glyph would leak into the
  // wash at 15% opacity otherwise).
  const effectiveSrc = errored ? TRANSPARENT_PIXEL : (src ?? TRANSPARENT_PIXEL);
  return (
    <div aria-hidden="true" className="pointer-events-none fixed inset-x-0 top-0 -z-10 h-105 overflow-hidden">
      <img
        key={effectiveSrc}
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

/** Provides the pinned/hovered poster state and renders the ambient layer.
 *  `children` is passed through unchanged, so a state change re-renders only
 *  this layer — the shell subtree stays put. */
export function PosterHoverProvider({ children }: { children: ReactNode }) {
  const [hoveredSrc, setHoveredSrc] = useState<string | null>(null);
  const [pinnedSrc, setPinnedSrc] = useState<string | null>(null);
  const [defaultSrc, setDefaultSrc] = useState<string | null>(null);
  // A ref keeps the hover setter stable (the pin must be readable without
  // re-creating the context value on every pin change).
  const pinnedRef = useRef<string | null>(null);
  const pin = useCallback((src: string | null) => {
    pinnedRef.current = src;
    setPinnedSrc(src);
    // A new pin must not flash a stale hover underneath it.
    setHoveredSrc(null);
  }, []);
  const setter = useCallback((src: string | null) => {
    if (pinnedRef.current) return;
    setHoveredSrc(src);
  }, []);
  // Stable so usePosterDefault's effect only re-runs when its src argument
  // actually changes.
  const setDefault = useCallback((src: string | null) => {
    setDefaultSrc(src);
  }, []);
  return (
    <PosterPinContext.Provider value={pin}>
      <PosterHoverSetterContext.Provider value={setter}>
        <PosterDefaultSetterContext.Provider value={setDefault}>
          {children}
          {/* Pin wins over hover; hover wins over the page default. */}
          <PosterAmbient src={pinnedSrc ?? hoveredSrc ?? defaultSrc} />
        </PosterDefaultSetterContext.Provider>
      </PosterHoverSetterContext.Provider>
    </PosterPinContext.Provider>
  );
}
