import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Home, Shield } from "lucide-react";
import { AdminSidebarNav } from "@/components/admin/AdminSidebarNav";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { isActive, navFor, RailLink } from "@/components/shell/ShellNav";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Desktop left rail — a full-height glass dock starting at the viewport top.
 *  `collapsed` shrinks it to an icon dock; AppShell owns the shared width, so
 *  the header offset and content column animate in sync. */
export const ShellRail = memo(function ShellRail({
  isAdmin,
  collapsed,
}: {
  isAdmin: boolean;
  collapsed: boolean;
}) {
  const { pathname } = useLocation();
  const theme = useTheme();
  const items = navFor(theme?.layout.navSet);
  const large = theme?.layout.targets === "large";
  const inAdmin = isAdmin && isActive(pathname, "/admin");

  return (
    <nav
      id="shell-rail"
      className="shell-rail chrome-border fixed bottom-0 start-0 top-0 z-40 hidden flex-col border-e chrome-scrim backdrop-blur-xl transition-width duration-300 ease-out lg:flex"
    >
      {/* Brand lockup — the rail's own header row. The mark is oversized to
          keep decent margins in the taller row; the wordmark drops in the dock. */}
      <Link
        to="/"
        aria-label={collapsed ? strings.brand.name : undefined}
        title={collapsed ? strings.brand.tagline : undefined}
        className={cn(
          "flex h-20 shrink-0 items-center transition-opacity hover:opacity-80 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          collapsed ? "justify-center" : "gap-2.5 px-gutter-desktop",
        )}
      >
        <MarinerMark size={collapsed ? 48 : 64} aria-hidden="true" />
        {!collapsed && (
          <span className="truncate text-headline-md font-headline-md font-bold text-accent-sea-glass">
            {strings.brand.name}
          </span>
        )}
      </Link>

      {inAdmin ? (
        <AdminSidebarNav collapsed={collapsed} />
      ) : (
        <div className="scrollbar-hidden min-h-0 flex-1 space-y-2 overflow-y-auto px-4 py-2">
          {items.map((item) => (
            <RailLink key={item.to} {...item} collapsed={collapsed} large={large} />
          ))}
        </div>
      )}

      {isAdmin && (
        <div className="chrome-border shrink-0 border-t px-4 py-2.5">
          {inAdmin ? (
            <RailLink to="/" label={strings.admin.backToHome} icon={Home} collapsed={collapsed} />
          ) : (
            <RailLink to="/admin" label={strings.shell.nav.admin} icon={Shield} collapsed={collapsed} />
          )}
        </div>
      )}
    </nav>
  );
});
