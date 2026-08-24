/* eslint-disable react-refresh/only-export-components -- isActive is a plain
   function export consumed by the rail + bottom nav (shadcn-style precedent). */
import { Link, useLocation } from "@tanstack/react-router";
import { Download, Film, Heart, Home, Library, Tags, Users } from "lucide-react";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Primary desktop rail navigation (11). */
export const PRIMARY_NAV = [
  { to: "/", label: strings.shell.nav.home, icon: Home },
  { to: "/library", label: strings.shell.nav.libraries, icon: Film },
  { to: "/genres", label: strings.shell.nav.genres, icon: Tags },
  { to: "/collections", label: strings.shell.nav.collections, icon: Library },
  { to: "/favorites", label: strings.shell.nav.favorites, icon: Heart },
  { to: "/people", label: strings.shell.nav.people, icon: Users },
  { to: "/downloads", label: strings.downloads.title, icon: Download },
] as const;

/** Bottom-nav subset — Home + Libraries + Favorites, drawn from PRIMARY_NAV
 *  so icons/Labels never drift from the rail. Admin is appended when the
 *  user is an admin (same condition as the rail). */
export const BOTTOM_NAV = PRIMARY_NAV.filter(
  (item) => item.to === "/" || item.to === "/library" || item.to === "/favorites",
);

/** True when `to` matches the current route (`/` matches exactly, others by prefix). */
export function isActive(pathname: string, to: string): boolean {
  return to === "/" ? pathname === "/" : pathname === to || pathname.startsWith(`${to}/`);
}

/** Rail link — highlights when its route is active (`exact` matches only the
 *  exact path, e.g. the admin Overview entry). */
export function RailLink({
  to,
  label,
  icon: Icon,
  exact,
}: {
  to: string;
  label: string;
  icon: typeof Home;
  exact?: boolean;
}) {
  const { pathname } = useLocation();
  const active = exact ? pathname === to : isActive(pathname, to);
  return (
    <Link
      to={to}
      // Keep TanStack's internal active state (which drives its automatic
      // aria-current) in sync with the manual match below: exact for "/" and
      // the admin Overview entry, prefix for everything else.
      activeOptions={{ exact: exact ?? to === "/" }}
      className={cn(
        "flex items-center gap-3 rounded-lg border px-4 py-3 transition-all active:scale-95",
        active
          ? "border-accent-sea-glass/30 bg-accent-sea-glass/15 text-accent-sea-glass"
          : "border-transparent text-on-surface-variant hover:bg-surface-variant",
      )}
    >
      <Icon className="h-5 w-5" />
      <span>{label}</span>
    </Link>
  );
}
