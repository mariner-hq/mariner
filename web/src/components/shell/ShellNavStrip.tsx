import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Shield } from "lucide-react";
import { isActive, navFor } from "@/components/shell/ShellNav";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Header navigation for the `top` and `tiles` layout roles. One component,
 *  two densities — the theme's `data-nav` value picks it; no component forks
 *  on a persona or theme id. */
export const ShellNavStrip = memo(function ShellNavStrip({
  variant,
  isAdmin,
}: {
  variant: "top" | "tiles";
  isAdmin: boolean;
}) {
  const { pathname } = useLocation();
  const items = navFor(useTheme()?.layout.navSet);
  const adminActive = isActive(pathname, "/admin");
  const tiles = variant === "tiles";

  return (
    <nav
      aria-label={strings.shell.primaryNav}
      className={cn(
        "shell-nav-strip chrome-border fixed inset-x-0 top-16 z-30 hidden border-b bg-surface-container-low/30 backdrop-blur-xl lg:block",
        tiles && "border-b-2 border-outline bg-surface-container-high",
      )}
    >
      <ul
        className={cn(
          "mx-auto flex max-w-5xl items-center",
          tiles ? "gap-3 px-6 py-4" : "gap-1 px-6 py-2",
        )}
      >
        {items.map(({ to, label, icon: Icon }) => {
          const active = isActive(pathname, to);
          return (
            <li key={to} className={tiles ? "min-w-0 flex-1" : "shrink-0"}>
              <Link
                to={to}
                aria-label={label}
                className={cn(
                  "flex items-center justify-center rounded-xl border-2 transition-colors",
                  tiles
                    ? "gap-3 px-5 py-4 text-lg font-semibold"
                    : "gap-2 border-transparent px-3 py-2 text-sm font-medium",
                  active
                    ? "border-accent-sea-glass/30 bg-accent-sea-glass/15 text-accent-sea-glass"
                    : "border-transparent text-on-surface-variant hover:bg-surface-variant hover:text-on-surface",
                )}
              >
                <Icon className={tiles ? "h-5 w-5" : "h-4 w-4"} aria-hidden="true" />
                <span className={tiles ? undefined : "hidden xl:inline"}>{label}</span>
              </Link>
            </li>
          );
        })}
        {isAdmin && (
          <li className={tiles ? "shrink-0" : "ml-auto shrink-0"}>
            <Link
              to="/admin"
              aria-label={strings.shell.nav.admin}
              aria-current={adminActive ? "page" : undefined}
              className={cn(
                "flex items-center justify-center rounded-xl border-2 transition-colors",
                tiles
                  ? "gap-3 px-5 py-4 text-lg font-semibold"
                  : "gap-2 border-transparent px-3 py-2 text-sm font-medium",
                adminActive
                  ? "border-accent-sea-glass/30 bg-accent-sea-glass/15 text-accent-sea-glass"
                  : "border-transparent text-on-surface-variant hover:bg-surface-variant hover:text-on-surface",
              )}
            >
              <Shield className={tiles ? "h-5 w-5" : "h-4 w-4"} aria-hidden="true" />
              <span className={tiles ? undefined : "hidden xl:inline"}>
                {strings.shell.nav.admin}
              </span>
            </Link>
          </li>
        )}
      </ul>
    </nav>
  );
});
