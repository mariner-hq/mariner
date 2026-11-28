import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Shield } from "lucide-react";
import { BOTTOM_NAV, isActive } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Mobile bottom nav — the shell's nav subset + Admin (11). When the theme's
 *  nav role is `bottom`, the same bar is the primary navigation at every
 *  breakpoint. */
export const ShellBottomNav = memo(function ShellBottomNav({
  isAdmin,
  primary = false,
}: {
  isAdmin: boolean;
  primary?: boolean;
}) {
  const { pathname } = useLocation();
  const adminActive = isActive(pathname, "/admin");
  const itemClass =
    "flex flex-col items-center justify-center rounded-lg transition-transform active:scale-90 h-12 w-16";
  return (
    <nav
      className={cn(
        "fixed bottom-0 left-0 z-40 flex w-full items-center justify-around rounded-t-xl border-t border-outline-variant bg-surface-container-high px-gutter-mobile py-2 shadow-lg",
        !primary && "lg:hidden",
      )}
    >
      {BOTTOM_NAV.map(({ to, label, icon: Icon }) => {
        const active = isActive(pathname, to);
        return (
          <Link
            key={to}
            to={to}
            aria-label={label}
            aria-current={active ? "page" : undefined}
            className={cn(
              itemClass,
              active ? "bg-accent-sea-glass text-on-primary" : "text-on-surface-variant",
            )}
          >
            <Icon className="h-5 w-5" />
            <span className="mt-1 text-label-md">
              {label}
            </span>
          </Link>
        );
      })}
      {isAdmin && (
        <Link
          to="/admin"
          aria-label={strings.shell.nav.admin}
          aria-current={adminActive ? "page" : undefined}
          className={cn(
            itemClass,
            adminActive ? "bg-accent-sea-glass text-on-primary" : "text-on-surface-variant",
          )}
        >
          <Shield className="h-5 w-5" />
          <span className="mt-1 text-label-md">
            {strings.shell.nav.admin}
          </span>
        </Link>
      )}
    </nav>
  );
});
