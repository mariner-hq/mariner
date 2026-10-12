import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Shield } from "lucide-react";
import { BOTTOM_NAV, isActive, type NavItem } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Mobile bottom nav — the active shell's nav subset + Admin (11). Persona
 *  shells pass their own (smaller, persona-appropriate) nav so the mobile bar
 *  matches the desktop tiles. */
export const ShellBottomNav = memo(function ShellBottomNav({
  isAdmin,
  items = BOTTOM_NAV,
  largeTargets = false,
}: {
  isAdmin: boolean;
  items?: readonly NavItem[];
  largeTargets?: boolean;
}) {
  const { pathname } = useLocation();
  const adminActive = isActive(pathname, "/admin");
  const itemClass = cn(
    "flex flex-col items-center justify-center rounded-lg transition-transform active:scale-90",
    largeTargets ? "h-14 w-20" : "h-12 w-16",
  );
  return (
    <nav className="fixed bottom-0 left-0 z-40 flex w-full items-center justify-around rounded-t-xl border-t border-outline-variant bg-surface-container-high px-gutter-mobile py-2 shadow-lg lg:hidden">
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
