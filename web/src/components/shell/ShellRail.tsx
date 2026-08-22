import { memo } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import { Home, Shield } from "lucide-react";
import { AdminSidebarNav } from "@/components/admin/AdminSidebarNav";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { isActive, PRIMARY_NAV, RailLink } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";

/** Desktop left rail — brand block + navigation. On admin routes the primary
 *  nav is replaced by the grouped admin nav (`AdminSidebarNav`) with a
 *  "Back to home" exit link; everywhere else the primary nav shows with the
 *  Admin entry pinned at the bottom (11). */
export const ShellRail = memo(function ShellRail({ isAdmin }: { isAdmin: boolean }) {
  const { pathname } = useLocation();
  const inAdmin = isAdmin && isActive(pathname, "/admin");

  return (
    <nav className="fixed bottom-0 left-0 top-16 z-40 hidden w-64 flex-col border-r border-outline-variant bg-surface-container-high py-margin-main lg:flex">
      <Link
        to="/"
        className="mb-8 block rounded-lg px-gutter-desktop transition-opacity hover:opacity-80 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <h1 className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
          <MarinerLogo size={32} aria-hidden="true" />
          {strings.brand.name}
        </h1>
        <p className="mt-1 text-label-md opacity-70 text-on-surface-variant">{strings.brand.tagline}</p>
      </Link>
      {inAdmin ? (
        <AdminSidebarNav />
      ) : (
        <div className="flex-1 space-y-2 px-4">
          {PRIMARY_NAV.map((item) => (
            <RailLink key={item.to} {...item} />
          ))}
        </div>
      )}
      {isAdmin && (
        <div className="mt-auto px-4">
          <div className="mx-2 mb-4 h-px bg-outline-variant/30" />
          {inAdmin ? (
            <Link
              to="/"
              className="flex items-center gap-3 rounded-lg border border-transparent px-4 py-3 text-on-surface-variant transition-all hover:bg-surface-variant active:scale-95"
            >
              <Home className="h-5 w-5" />
              <span>{strings.admin.backToHome}</span>
            </Link>
          ) : (
            <RailLink to="/admin" label={strings.shell.nav.admin} icon={Shield} />
          )}
        </div>
      )}
    </nav>
  );
});
