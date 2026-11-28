import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Shield } from "lucide-react";
import { BOTTOM_NAV, isActive, type NavItem } from "@/components/shell/ShellNav";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Mobile bottom nav — the shell's nav subset + Admin (11). When the theme's
 *  nav role is `bottom`, the same bar is the primary navigation at every
 *  breakpoint and follows the theme's `navSet`; the `targets` role grows the
 *  tap targets for kid/grandparent packs. */
export const ShellBottomNav = memo(function ShellBottomNav({
  isAdmin,
  primary = false,
  items = BOTTOM_NAV,
}: {
  isAdmin: boolean;
  primary?: boolean;
  items?: readonly NavItem[];
}) {
  const { pathname } = useLocation();
  const theme = useTheme();
  const largeTargets = theme?.layout.targets === "large";
  const adminActive = isActive(pathname, "/admin");
  const itemClass = cn(
    "flex flex-col items-center justify-center rounded-lg transition-transform active:scale-90",
    largeTargets ? "h-14 w-20" : "h-12 w-16",
  );
  return (
    <nav
      aria-label={strings.shell.primaryNav}
      className={cn(
        "scrollbar-hidden fixed bottom-0 left-0 z-40 flex w-full items-center justify-around gap-1 overflow-x-auto rounded-t-xl border-t border-outline-variant bg-surface-container-high px-gutter-mobile py-2 shadow-lg",
        !primary && "lg:hidden",
      )}
    >
      {items.map(({ to, label, icon: Icon }) => {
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
            <Icon className={largeTargets ? "h-6 w-6" : "h-5 w-5"} />
            <span className={cn("mt-1", largeTargets ? "text-body-md" : "text-label-md")}>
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
          <Shield className={largeTargets ? "h-6 w-6" : "h-5 w-5"} />
          <span className={cn("mt-1", largeTargets ? "text-body-md" : "text-label-md")}>
            {strings.shell.nav.admin}
          </span>
        </Link>
      )}
    </nav>
  );
});
