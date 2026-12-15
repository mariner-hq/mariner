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

/** Shared view-mode options; sort options are backend-driven and live in `@/lib/browse-model`. */
export const VIEW_OPTIONS: readonly ViewOption<ViewMode>[] = VIEW_MODES.map((value) => ({
  value,
  label: VIEW_LABELS[value],
  icon: VIEW_ICONS[value],
}));

/** One shape for every browse toolbar control, so the row lines up at a uniform height. */
export const TOOLBAR_CONTROL_CLASSES =
  "inline-flex min-h-11 items-center gap-2.5 rounded-xl border chrome-border bg-surface-container/85 px-4 text-body-md font-semibold text-on-surface transition-colors hover:bg-surface-container-high";
