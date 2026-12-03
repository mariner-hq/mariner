import { ADMIN_NAV_GROUPS, ADMIN_NAV_OVERVIEW } from "@/components/admin/admin-nav";
import { RailLink } from "@/components/shell/ShellNav";
import { cn } from "@/lib/utils";

/** Grouped admin nav for the desktop rail (lg+), replacing the primary nav on admin
 *  routes; the mobile pill bar shares its item definitions. */
export function AdminSidebarNav({ collapsed = false }: { collapsed?: boolean }) {
  return (
    <div
      className={cn(
        "scrollbar-hidden min-h-0 flex-1 space-y-6 overflow-y-auto px-4 py-2",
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
        <div key={group.label} className="space-y-2">
          {!collapsed && (
            <p className="px-4 text-label-md uppercase tracking-wider text-on-surface-variant">{group.label}</p>
          )}
          {group.items.map((item) => (
            <RailLink key={item.to} to={item.to} label={item.label} icon={item.icon} collapsed={collapsed} />
          ))}
        </div>
      ))}
    </div>
  );
}
