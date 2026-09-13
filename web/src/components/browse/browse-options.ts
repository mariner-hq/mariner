import { Grid2x2, List, type LucideIcon } from "lucide-react";
import { SORT_MODES, VIEW_MODES, type SortMode, type ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import type { SortOption } from "@/components/browse/SortMenu";
import type { ViewOption } from "@/components/browse/ViewToggle";

const SORT_LABELS: Record<SortMode, string> = {
  recent: strings.library.recentlyAdded,
  title: strings.library.title,
  year: strings.library.year,
};

const VIEW_LABELS: Record<ViewMode, string> = {
  grid: strings.library.gridView,
  list: strings.library.listView,
};

const VIEW_ICONS: Record<ViewMode, LucideIcon> = {
  grid: Grid2x2,
  list: List,
};

/** Shared option sets for the sort menu and view toggle. */
export const SORT_OPTIONS: readonly SortOption<SortMode>[] = SORT_MODES.map((value) => ({
  value,
  label: SORT_LABELS[value],
}));

export const VIEW_OPTIONS: readonly ViewOption<ViewMode>[] = VIEW_MODES.map((value) => ({
  value,
  label: VIEW_LABELS[value],
  icon: VIEW_ICONS[value],
}));
