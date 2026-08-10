import { Link } from "@tanstack/react-router";
import { cn } from "@/lib/utils";
import type { SortMode } from "@/lib/constants";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

interface LibrarySwitcherProps {
  libraries: LibraryResponse[];
  activeId: string;
  sort: SortMode;
  view: "grid" | "list";
}

/** Horizontal scrollable pill bar for switching between libraries. */
export function LibrarySwitcher({ libraries, activeId, sort, view }: LibrarySwitcherProps) {
  return (
    <div className="scrollbar-hidden mb-6 -mx-gutter-mobile overflow-x-auto px-gutter-mobile md:-mx-gutter-desktop md:px-gutter-desktop">
      <div className="flex gap-2">
        {libraries.map((lib) => {
          const active = lib.id === activeId;
          return (
            <Link
              key={lib.id}
              to="/library"
              search={{ library: lib.id, sort, view }}
              className={cn(
                "shrink-0 rounded-full border px-4 py-1.5 text-label-md uppercase tracking-wider transition-colors",
                active
                  ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                  : "border-outline-variant text-on-surface-variant hover:text-on-surface",
              )}
            >
              {lib.name}
            </Link>
          );
        })}
      </div>
    </div>
  );
}
