import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Shield } from "lucide-react";
import { PRIMARY_NAV, isActive, RailLink } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Grandparent navigation keeps a short, prominent list with full-size labels
 *  and generous tap targets (the type scale and palette ride [data-persona]). */
const GRANDPARENT_PATHS = new Set<string>(["/", "/library", "/favorites", "/genres"]);
const GRANDPARENT_ITEMS = PRIMARY_NAV.filter((item) => GRANDPARENT_PATHS.has(item.to));

export const GrandparentShell = memo(function GrandparentShell({ isAdmin }: { isAdmin: boolean }) {
  const { pathname } = useLocation();
  return (
    <nav
      id="shell-rail"
      aria-label={strings.persona.grandparentNav}
      className="fixed bottom-0 left-0 top-0 z-40 hidden w-64 flex-col border-r border-white/10 bg-surface-container-low/40 p-4 backdrop-blur-xl lg:flex"
    >
      <div className="flex flex-1 flex-col gap-2 overflow-y-auto">
        {GRANDPARENT_ITEMS.map(({ to, label, icon: Icon }) => (
          <Link
            key={to}
            to={to}
            className={cn(
              "flex min-h-14 items-center gap-3 rounded-xl border px-4 text-xl font-semibold transition-colors",
              isActive(pathname, to)
                ? "border-accent-sea-glass/40 bg-accent-sea-glass/15 text-accent-sea-glass"
                : "border-transparent text-on-surface hover:bg-surface-variant",
            )}
          >
            <Icon className="h-7 w-7" aria-hidden="true" />
            {label}
          </Link>
        ))}
      </div>
      {isAdmin && (
        <div className="shrink-0 border-t border-white/10 pt-3">
          <RailLink to="/admin" label={strings.shell.nav.admin} icon={Shield} />
        </div>
      )}
    </nav>
  );
});
