import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { isActive } from "@/components/shell/ShellNav";
import { cn } from "@/lib/utils";
import type { NavItem } from "@/features/personas/lib/shells";

/** Simplified tile navigation for the kid / grandparent shells — a wide strip
 *  of large targets beneath the top bar, replacing the standard rail. */
export const PersonaTileNav = memo(function PersonaTileNav({
  nav,
  largeTargets,
}: {
  nav: readonly NavItem[];
  largeTargets: boolean;
}) {
  const { pathname } = useLocation();
  return (
    <nav
      aria-label="Primary"
      className="fixed left-0 right-0 top-16 z-30 hidden border-b border-white/10 bg-surface-container-low/40 px-4 py-3 backdrop-blur-xl lg:block"
    >
      <ul className="mx-auto flex max-w-4xl flex-wrap gap-3">
        {nav.map((item) => {
          const active = isActive(pathname, item.to);
          return (
            <li key={item.to}>
              <Link
                to={item.to}
                className={cn(
                  "flex items-center rounded-xl border transition-colors active:scale-95",
                  largeTargets
                    ? "gap-3 px-6 py-4 text-headline-md font-headline-md"
                    : "gap-2 px-5 py-3 text-body-lg",
                  active
                    ? "border-accent-sea-glass/40 bg-accent-sea-glass/15 text-accent-sea-glass"
                    : "border-outline-variant/40 text-on-surface-variant hover:bg-surface-variant",
                )}
              >
                <item.icon
                  className={largeTargets ? "h-7 w-7" : "h-6 w-6"}
                  aria-hidden="true"
                />
                {item.label}
              </Link>
            </li>
          );
        })}
      </ul>
    </nav>
  );
});
