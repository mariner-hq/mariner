/* eslint-disable react-refresh/only-export-components -- isActive is a plain
   function export consumed by the rail + bottom nav (shadcn-style precedent). */
import { Link, useLocation } from "@tanstack/react-router";
import { Download, Film, Heart, Home, Library, Music2, Tags, Users } from "lucide-react";
import { strings } from "@/lib/strings";
import { surfaces } from "@/lib/surfaces";
import { cn } from "@/lib/utils";

const destinations = [
  { to: "/", label: strings.shell.nav.home, icon: Home },
  { to: "/library", label: strings.shell.nav.libraries, icon: Film },
  { to: "/music", label: strings.music.title, icon: Music2 },
  { to: "/genres", label: strings.shell.nav.genres, icon: Tags },
  { to: "/collections", label: strings.shell.nav.collections, icon: Library },
  { to: "/favorites", label: strings.shell.nav.favorites, icon: Heart },
  { to: "/people", label: strings.shell.nav.people, icon: Users },
  { to: "/downloads", label: strings.downloads.title, icon: Download },
] as const;
export const PRIMARY_NAV = destinations.filter(({ to }) => surfaces.music || to !== "/music");

/** Bottom-nav subset drawn from PRIMARY_NAV so icons/labels never drift from
 *  the rail; the admin entry is appended by the caller. */
export const BOTTOM_NAV: readonly NavItem[] = PRIMARY_NAV.filter(
  (item) => item.to === "/" || item.to === "/library" || item.to === "/music" || item.to === "/favorites",
);

/** A navigation destination (a `PRIMARY_NAV` entry). */
export type NavItem = (typeof PRIMARY_NAV)[number];

/** Theme `navSet` filters; components never branch on a persona or theme id. */
export const SIMPLE_NAV: readonly NavItem[] = PRIMARY_NAV.filter((item) =>
  ["/", "/library", "/music", "/favorites", "/downloads"].includes(item.to),
);

export const KID_NAV: readonly NavItem[] = PRIMARY_NAV.filter((item) =>
  ["/", "/library", "/favorites"].includes(item.to),
);

export function navFor(
  navSet: "full" | "simple" | "kid" | null | undefined,
): readonly NavItem[] {
  if (navSet === "kid") return KID_NAV;
  if (navSet === "simple") return SIMPLE_NAV;
  return PRIMARY_NAV;
}

/** True when `to` matches the current route (`/` matches exactly, others by prefix). */
export function isActive(pathname: string, to: string): boolean {
  if (to === "/music" && (pathname.startsWith("/album/") || pathname.startsWith("/artist/"))) return true;
  return to === "/" ? pathname === "/" : pathname === to || pathname.startsWith(`${to}/`);
}

/** Rail link that highlights when active (`exact` matches only the exact path).
 *  When collapsed the label leaves the DOM, so `aria-label` and native `title`
 *  keep it reachable for screen-reader and mouse users. */
export function RailLink({
  to,
  label,
  icon: Icon,
  exact,
  collapsed = false,
  large = false,
}: {
  to: string;
  label: string;
  icon: typeof Home;
  exact?: boolean;
  collapsed?: boolean;
  large?: boolean;
}) {
  const { pathname } = useLocation();
  const active = exact ? pathname === to : isActive(pathname, to);
  return (
    <Link
      to={to}
      // Keep TanStack's active state (which drives aria-current) in sync with
      // the manual match: exact for "/", prefix otherwise.
      activeOptions={{ exact: exact ?? to === "/" }}
      aria-label={collapsed ? label : undefined}
      title={collapsed ? label : undefined}
      className={cn(
        "flex w-full items-center rounded-lg border transition-all motion-allowed:active:scale-95",
        collapsed ? "h-11 justify-center px-0" : "gap-3 px-4 py-3",
        large && !collapsed && "py-4 text-lg",
        active
          ? "border-accent-sea-glass bg-accent-sea-glass text-on-primary"
          : "border-transparent text-on-surface-variant hover:bg-surface-variant",
      )}
    >
      <Icon className={large && !collapsed ? "h-6 w-6" : "h-5 w-5"} aria-hidden="true" />
      {!collapsed && <span>{label}</span>}
    </Link>
  );
}
