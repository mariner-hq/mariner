import { Grid2x2, List, type LucideIcon } from "lucide-react";
import { VIEW_MODES, type ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import type { ViewOption } from "@/components/browse/ViewToggle";

const VIEW_LABELS: Record<ViewMode, string> = {
  grid: strings.library.gridView,
  list: strings.library.listView,
};

const VIEW_ICONS: Record<ViewMode, LucideIcon> = {
  grid: Grid2x2,
  list: List,
};

/** Shared view-mode option set. Sort options are multi-key and backend-driven,
 *  so they live with the browse model in `@/lib/browse-model`. */
export const VIEW_OPTIONS: readonly ViewOption<ViewMode>[] = VIEW_MODES.map((value) => ({
  value,
  label: VIEW_LABELS[value],
  icon: VIEW_ICONS[value],
}));

/**
 * One shape for every control in a browse toolbar row. The sort menu, the
 * filter sheet trigger, the view switcher, and any page action button all
 * render at the same height, so the row lines up instead of stepping.
 */
export const TOOLBAR_CONTROL_CLASSES =
  "inline-flex h-9 items-center gap-2 rounded-lg border border-outline-variant bg-surface-container-high px-3 text-label-md text-on-surface transition-colors hover:bg-surface-container";
