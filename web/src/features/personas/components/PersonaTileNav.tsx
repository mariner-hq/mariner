import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { isActive } from "@/components/shell/ShellNav";
import { cn } from "@/lib/utils";
import type { PersonaKind } from "@/features/personas/lib/persona";
import type { NavItem } from "@/features/personas/lib/shells";

/** Playful per-tile gradients for the kid shell — cycling so adjacent tiles
 *  never repeat a colour. */
const KID_TILE_COLORS = [
  "from-rose-400 to-orange-300",
  "from-sky-400 to-cyan-300",
  "from-violet-400 to-fuchsia-300",
  "from-emerald-400 to-lime-300",
  "from-amber-400 to-yellow-300",
];

/** Simplified tile navigation for the kid / grandparent shells — a wide strip
 *  of large targets beneath the top bar, replacing the standard rail. The
 *  styling branches once on the persona: kid is bright and bouncy, grandparent
 *  is high-contrast and calm. */
export const PersonaTileNav = memo(function PersonaTileNav({
  persona,
  nav,
}: {
  persona: PersonaKind;
  nav: readonly NavItem[];
}) {
  const { pathname } = useLocation();
  const isKid = persona === "kid";
  return (
    <nav
      aria-label="Primary"
      className={cn(
        "fixed left-0 right-0 top-16 z-30 hidden lg:block",
        isKid
          ? "border-b border-white/10 bg-surface-container-low/50 backdrop-blur-xl"
          : "border-b-2 border-outline bg-surface-container-high",
      )}
    >
      <ul className="mx-auto flex max-w-5xl flex-nowrap gap-4 px-6 py-5">
        {nav.map((item, index) => {
          const active = isActive(pathname, item.to);
          return (
            <li key={item.to} className="min-w-0 flex-1">
              <Link
                to={item.to}
                className={cn(
                  "flex items-center justify-center rounded-3xl border-2 transition-transform",
                  isKid
                    ? cn(
                        "gap-3 bg-gradient-to-br px-6 py-6 text-xl font-bold text-white shadow-lg hover:-translate-y-0.5 hover:scale-[1.03] active:scale-95",
                        KID_TILE_COLORS[index % KID_TILE_COLORS.length],
                        active ? "border-white ring-4 ring-white/70" : "border-white/30",
                      )
                    : cn(
                        "gap-4 px-6 py-7 text-2xl font-bold",
                        active
                          ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                          : "border-outline-variant bg-surface-container text-on-surface hover:bg-surface-container-highest",
                      ),
                )}
              >
                <item.icon className={isKid ? "h-8 w-8" : "h-9 w-9"} aria-hidden="true" />
                {item.label}
              </Link>
            </li>
          );
        })}
      </ul>
    </nav>
  );
});
