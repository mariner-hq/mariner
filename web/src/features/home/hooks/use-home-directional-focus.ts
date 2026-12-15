import { useEffect, useRef } from "react";

export function useHomeDirectionalFocus(ready: boolean) {
  const region = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const root = region.current;
    // Only a directional host opts in. Ordinary desktop arrows scroll natively.
    if (!ready || !root?.closest('[data-input="directional"]')) return;
    const keydown = (event: KeyboardEvent) => navigateHomeControls(event, root);
    root.addEventListener("keydown", keydown);
    return () => root.removeEventListener("keydown", keydown);
  }, [ready]);
  return region;
}

/** Spatial navigation for Home's media controls. Tabs, menus, text inputs,
 * the player and browser shortcuts continue to use their normal input model. */
function navigateHomeControls(event: KeyboardEvent, region: HTMLElement) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const active = event.target;
  if (!(active instanceof HTMLElement) || !active.matches("button, a[href]")) return;
  if (active.closest("[role=dialog], [role=menu], [aria-haspopup]")) return;

  const horizontal = event.key === "ArrowLeft" || event.key === "ArrowRight";
  if (!horizontal && event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
  const direction = event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 1;
  const origin = active.getBoundingClientRect();
  const x = origin.left + origin.width / 2;
  const y = origin.top + origin.height / 2;
  let best: HTMLElement | null = null;
  let bestCost = Infinity;

  for (const candidate of region.querySelectorAll<HTMLElement>("button:not(:disabled), a[href]")) {
    if (candidate === active || candidate.tabIndex < 0 || candidate.closest("[role=dialog], [role=menu], [inert]")) continue;
    const bounds = candidate.getBoundingClientRect();
    if (!bounds.width || !bounds.height) continue;
    const dx = bounds.left + bounds.width / 2 - x;
    const dy = bounds.top + bounds.height / 2 - y;
    const forward = (horizontal ? dx : dy) * direction;
    if (forward < 4) continue;

    // Keep movement in the same row or column when a similarly close
    // candidate exists, instead of jumping to an unrelated nearby action.
    const drift = Math.abs(horizontal ? dy : dx);
    const cost = forward + drift * 2;
    if (cost < bestCost && getComputedStyle(candidate).visibility === "visible") {
      bestCost = cost;
      best = candidate;
    }
  }

  if (!best) return;
  event.preventDefault();
  best.focus({ preventScroll: true });
  best.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "auto" });
}
