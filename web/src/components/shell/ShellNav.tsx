/* eslint-disable react-refresh/only-export-components -- isActive is a plain
   function export consumed by the rail + bottom nav (shadcn-style precedent). */
import { Link, useLocation } from "@tanstack/react-router";
import { Download, Film, Heart, Home, Inbox, Library, Tags, Users } from "lucide-react";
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

/** Non-admin request inbox destination. Kept out of `PRIMARY_NAV` because the
 *  admin already owns an inbox in the admin rail, and the persona shells
 *  deliberately keep their simplified nav. */
export const REQUESTS_NAV = {
  to: "/requests",
  label: strings.requests.title,
  icon: Inbox,
} as const;

/** Bottom-nav subset — Home + Libraries + Favorites, drawn from PRIMARY_NAV
 *  so icons/Labels never drift from the rail. Admin is appended when the
 *  user is an admin (same condition as the rail). */
export const BOTTOM_NAV = PRIMARY_NAV.filter(
  (item) => item.to === "/" || item.to === "/library" || item.to === "/favorites",
);

/** A navigation destination. Structural (not a literal union of `PRIMARY_NAV`
 *  entries) so feature destinations like the request inbox can join the rail
 *  without widening the core nav array. */
export interface NavItem {
  to: string;
  label: string;
  icon: typeof Home;
}

/** True when `to` matches the current route (`/` matches exactly, others by prefix). */
export function isActive(pathname: string, to: string): boolean {
  return to === "/" ? pathname === "/" : pathname === to || pathname.startsWith(`${to}/`);
}

/** Rail link — highlights when its route is active (`exact` matches only the
 *  exact path, e.g. the admin Overview entry). In the collapsed icon dock the
 *  label leaves the DOM: the link keeps its name via `aria-label` and native
 *  `title`, so mouse and screen-reader users both reach every destination. */
export function RailLink({
  to,
  label,
  icon: Icon,
  exact,
  collapsed = false,
  badge,
}: {
  to: string;
  label: string;
  icon: typeof Home;
  exact?: boolean;
  collapsed?: boolean;
  /** Optional count pill (the admin request inbox). */
  badge?: number;
}) {
  const { pathname } = useLocation();
  const active = exact ? pathname === to : isActive(pathname, to);
  const showBadge = typeof badge === "number" && badge > 0;
  const accessibleLabel = showBadge ? `${label} (${badge})` : label;
  return (
    <Link
      to={to}
      // Keep TanStack's internal active state (which drives its automatic
      // aria-current) in sync with the manual match below: exact for "/" and
      // the admin Overview entry, prefix for everything else.
      activeOptions={{ exact: exact ?? to === "/" }}
      aria-label={collapsed || showBadge ? accessibleLabel : undefined}
      title={collapsed ? accessibleLabel : undefined}
      className={cn(
        "relative flex w-full items-center rounded-lg border transition-all active:scale-95",
        collapsed ? "h-11 justify-center px-0" : "gap-3 px-4 py-3",
        active
          ? "border-accent-sea-glass/30 bg-accent-sea-glass/15 text-accent-sea-glass"
          : "border-transparent text-on-surface-variant hover:bg-surface-variant",
      )}
    >
      <Icon className="h-5 w-5" aria-hidden="true" />
      {!collapsed && <span>{label}</span>}
      {showBadge && (
        <span
          aria-hidden="true"
          className={cn(
            "inline-flex min-w-5 items-center justify-center rounded-full bg-accent-sea-glass px-1.5 text-[10px] font-semibold leading-5 text-on-primary",
            collapsed
              ? "absolute right-1 top-0.5"
              : "ml-auto",
          )}
        >
          {badge > 99 ? "99+" : badge}
        </span>
      )}
    </Link>
  );
}
