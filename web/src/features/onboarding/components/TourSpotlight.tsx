import { cssVars } from "@/lib/utils";

/**
 * Dims the page while keeping the current step's target visible. The visual
 * highlight is one transparent box with a huge spread shadow (geometry from
 * `--tour-*` custom properties — no inline layout styles). The full-viewport
 * scrim captures pointer events so the overlay is a coherent modal: pointer
 * and keyboard users are blocked from the background alike.
 */
export function TourSpotlight({ rect }: { rect: DOMRect | null }) {
  return (
    <>
      <div aria-hidden="true" className="z-tour-scrim fixed inset-0 cursor-default" />
      {rect && (
        <div
          aria-hidden="true"
          className="tour-spotlight transition-tour-spotlight pointer-events-none fixed rounded-2xl ring-2 ring-accent-sea-glass/70 duration-200 ease-out motion-reduce:transition-none"
          style={cssVars({
            "--tour-top": `${rect.top - 8}px`,
            "--tour-left": `${rect.left - 8}px`,
            "--tour-width": `${rect.width + 16}px`,
            "--tour-height": `${rect.height + 16}px`,
          })}
        />
      )}
    </>
  );
}
