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
import { ArtSourceContext } from "@/components/ui/art-source";

/** Stable setter so a hover re-renders the ambient layer, not every card. */
const PosterHoverSetterContext = createContext<(src: string | null) => void>(() => {});

/** Pins the ambient layer to one poster (detail pages own their backdrop); no-op elsewhere. */
const PosterPinContext = createContext<(src: string | null) => void>(() => {});

/** `undefined` outside the provider so usePosterDefault can skip the work. */
const PosterDefaultSetterContext = createContext<((src: string | null) => void) | undefined>(undefined);

/** No-op outside the provider so cards render standalone (tests, previews). */
export function useSetPosterHover(): (src: string | null) => void {
  return useContext(PosterHoverSetterContext);
}

/** While pinned, card hovers are ignored — the detail page's own art wins. */
export function usePosterPin(): (src: string | null) => void {
  return useContext(PosterPinContext);
}

/** Registers the page's default poster — the fallback when nothing is pinned or
 *  hovered. A `null` src is deliberately a NO-OP so the wash keeps the last art. */
export function usePosterDefault(src: string | null): void {
  const setDefault = useContext(PosterDefaultSetterContext);
  useEffect(() => {
    if (!setDefault || !src) return;
    setDefault(src);
  }, [src, setDefault]);
}

/** 1×1 transparent GIF so the layer can stay mounted and fade opacity instead
 *  of popping in/out. */
const TRANSPARENT_PIXEL = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

/** Decorative blurred, low-opacity echo of the pinned/hovered poster's colors. */
function PosterAmbient({ src }: { src: string | null }) {
  const resolve = useContext(ArtSourceContext);
  const url = src ? resolve(src) : null;
  return <AmbientImage key={url} src={url} />;
}

function AmbientImage({ src }: { src: string | null }) {
  const [errored, setErrored] = useState(false);
  // A failed art URL must not stick: a new poster tries again, or the broken
  // glyph would leak into the wash at 15% opacity.
  const effectiveSrc = errored ? TRANSPARENT_PIXEL : (src ?? TRANSPARENT_PIXEL);
  return (
    <div aria-hidden="true" className="poster-ambient pointer-events-none fixed inset-0 -z-10 overflow-hidden">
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
    </div>
  );
}

/** Renders the ambient layer above `children`; only this layer re-renders on state change. */
export function PosterHoverProvider({ children }: { children: ReactNode }) {
  const [hoveredSrc, setHoveredSrc] = useState<string | null>(null);
  const [pinnedSrc, setPinnedSrc] = useState<string | null>(null);
  const [defaultSrc, setDefaultSrc] = useState<string | null>(null);
  // A ref keeps the hover setter stable while the pin stays readable without
  // re-creating the context value on every pin change.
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
  // Stable so usePosterDefault's effect only re-runs when its src changes.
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
