import { ADMIN_NAV_GROUPS, ADMIN_NAV_OVERVIEW } from "@/components/admin/admin-nav";
import { RailLink } from "@/components/shell/ShellNav";
import { cn } from "@/lib/utils";

/** Grouped admin nav for the desktop rail (lg+), replacing the primary nav on admin
 *  routes; the mobile pill bar shares its item definitions. */
export function AdminSidebarNav({ collapsed = false }: { collapsed?: boolean }) {
  return (
    <div
      className={cn(
        "min-h-0 flex-1 space-y-5 overflow-y-auto overscroll-contain px-3 py-2",
        collapsed && "space-y-2",
      )}
    >
      <div className="space-y-2">
        <RailLink
          to={ADMIN_NAV_OVERVIEW.to}
          label={ADMIN_NAV_OVERVIEW.label}
          icon={ADMIN_NAV_OVERVIEW.icon}
          exact={ADMIN_NAV_OVERVIEW.exact}
          collapsed={collapsed}
        />
      </div>
      {ADMIN_NAV_GROUPS.map((group) => (
        <div key={group.label} className="space-y-1">
          {!collapsed && (
            <p className="px-4 pb-1 text-label-md font-semibold uppercase tracking-wider text-on-surface-variant">{group.label}</p>
          )}
          {group.items.map((item) => (
            <RailLink key={item.to} to={item.to} label={item.label} icon={item.icon} collapsed={collapsed} />
          ))}
        </div>
      ))}
    </div>
  );
}
