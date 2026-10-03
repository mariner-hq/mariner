import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Shield } from "lucide-react";
import { PRIMARY_NAV, isActive, RailLink } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Kid navigation is a short, large tile grid — Home, Libraries, Favorites.
 *  Admin is appended for an admin account; no other destinations. */
const KID_TILE_PATHS = new Set<string>(["/", "/library", "/favorites"]);
const KID_TILES = PRIMARY_NAV.filter((item) => KID_TILE_PATHS.has(item.to));

export const KidShell = memo(function KidShell({ isAdmin }: { isAdmin: boolean }) {
  const { pathname } = useLocation();
  return (
    <nav
      id="shell-rail"
      aria-label={strings.persona.kidNav}
      className="fixed bottom-0 left-0 top-0 z-40 hidden w-64 flex-col border-r border-white/10 bg-surface-container-low/40 p-4 backdrop-blur-xl lg:flex"
    >
      <div className="grid flex-1 grid-cols-2 content-start gap-3 overflow-y-auto">
        {KID_TILES.map(({ to, label, icon: Icon }) => (
          <Link
            key={to}
            to={to}
            className={cn(
              "flex min-h-24 flex-col items-center justify-center gap-2 rounded-2xl border text-base font-semibold transition-transform active:scale-95",
              isActive(pathname, to)
                ? "border-accent-sea-glass/40 bg-accent-sea-glass/15 text-accent-sea-glass"
                : "border-outline-variant bg-surface-container-high text-on-surface",
            )}
          >
            <Icon className="h-8 w-8" aria-hidden="true" />
            {label}
          </Link>
        ))}
      </div>
      {isAdmin && (
        <div className="shrink-0 pt-3">
          <RailLink to="/admin" label={strings.shell.nav.admin} icon={Shield} />
        </div>
      )}
    </nav>
  );
});
