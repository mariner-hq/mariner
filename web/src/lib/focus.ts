/**
 * Focus-management helpers shared by the modal/overlay primitives (Dialog,
 * DropdownMenu, Popover) so the trap/restore behavior is defined once.
 */

/** Selector for elements that participate in the tab order (no disabled or
 *  tabindex="-1" elements). */
export const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** All tab-focusable elements inside `root` (document order). */
export function focusablesIn(root: Element | null): HTMLElement[] {
  if (!root) return [];
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
}

/** The first tab-focusable element that comes after `root` in the document —
 *  used when closing a menu/Popover with Tab (the browser's default Tab would
 *  otherwise jump to the first element in the document). Descendants are
 *  excluded: `compareDocumentPosition` sets FOLLOWING for children too. */
export function nextFocusableAfter(root: Element | null): HTMLElement | null {
  if (!root) return null;
  const focusables = Array.from(document.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
  return (
    focusables.find((element) => {
      const position = root.compareDocumentPosition(element);
      const follows = (position & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
      const contained = (position & Node.DOCUMENT_POSITION_CONTAINED_BY) !== 0;
      return follows && !contained;
    }) ?? null
  );
}
