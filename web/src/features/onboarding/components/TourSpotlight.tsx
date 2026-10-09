/**
 * Dims the page while keeping the current step's target visible. The highlight
 * is one transparent box with a huge spread shadow, so there is no separate
 * scrim and no SVG mask to maintain. With no target (hidden on this viewport)
 * it falls back to a plain scrim and the callout centers itself.
 */
export function TourSpotlight({ rect }: { rect: DOMRect | null }) {
  if (!rect) {
    return <div aria-hidden="true" className="pointer-events-none fixed inset-0 z-[60] bg-overlay-scrim" />;
  }

  const padding = 8;
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none fixed z-[60] rounded-2xl ring-2 ring-accent-sea-glass/70 transition-all duration-200 ease-out motion-reduce:transition-none"
      style={{
        top: rect.top - padding,
        left: rect.left - padding,
        width: rect.width + padding * 2,
        height: rect.height + padding * 2,
        boxShadow: "0 0 0 9999px var(--color-overlay-scrim)",
      }}
    />
  );
}
