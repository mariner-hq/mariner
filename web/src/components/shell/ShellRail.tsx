import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Home, Shield } from "lucide-react";
import { AdminSidebarNav } from "@/components/admin/AdminSidebarNav";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { isActive, PRIMARY_NAV, REQUESTS_NAV, RailLink } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Desktop left rail — a full-height glass dock beside the top bar (it starts
 *  at the viewport top, never below the header). The brand row shares the top
 *  bar's 4rem line, the nav scrolls beneath it, and the admin entry stays
 *  pinned at the foot. `collapsed` shrinks the rail to an icon dock — the
 *  header offset and the content column follow the same width (AppShell owns
 *  the single source of truth), so all three surfaces animate in sync (11). */
export const ShellRail = memo(function ShellRail({
  isAdmin,
  collapsed,
  pendingRequests = 0,
}: {
  isAdmin: boolean;
  collapsed: boolean;
  pendingRequests?: number;
}) {
  const { pathname } = useLocation();
  const inAdmin = isAdmin && isActive(pathname, "/admin");

  return (
    <nav
      id="shell-rail"
      className={cn(
        "fixed bottom-0 left-0 top-0 z-40 hidden flex-col border-r border-white/10 bg-surface-container-low/30 backdrop-blur-xl lg:flex",
        collapsed ? "w-20" : "w-64",
        "transition-width duration-300 ease-out",
      )}
    >
      {/* Brand lockup — the rail's own header row. The mark is oversized on
          purpose (roughly double the pre-revamp size) with a taller row so
          the doubled mark keeps decent margins; the wordmark drops in the
          dock, where the logo centers to line up with the icon column. */}
      <Link
        to="/"
        aria-label={collapsed ? strings.brand.name : undefined}
        title={collapsed ? strings.brand.tagline : undefined}
        className={cn(
          "flex h-20 shrink-0 items-center transition-opacity hover:opacity-80 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          collapsed ? "justify-center" : "gap-2.5 px-gutter-desktop",
        )}
      >
        <MarinerLogo size={collapsed ? 48 : 64} aria-hidden="true" />
        {!collapsed && (
          <span className="truncate text-headline-md font-headline-md font-bold text-accent-sea-glass">
            {strings.brand.name}
          </span>
        )}
      </Link>

      {inAdmin ? (
        <AdminSidebarNav collapsed={collapsed} pendingRequests={pendingRequests} />
      ) : (
        <div className="scrollbar-hidden min-h-0 flex-1 space-y-2 overflow-y-auto px-4 py-2">
          {(isAdmin ? PRIMARY_NAV : [...PRIMARY_NAV, REQUESTS_NAV]).map((item) => (
            <RailLink key={item.to} {...item} collapsed={collapsed} />
          ))}
        </div>
      )}

      {isAdmin && (
        <div className="shrink-0 border-t border-white/10 px-4 py-2.5">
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
