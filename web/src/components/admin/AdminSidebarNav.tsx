import { ADMIN_NAV_GROUPS, ADMIN_NAV_OVERVIEW } from "@/components/admin/admin-nav";
import { RailLink } from "@/components/shell/ShellNav";

/** Grouped admin navigation for the desktop rail (lg+). Replaces the primary
 *  nav while an admin route is active (ShellRail); the mobile pill bar shares
 *  the same item definitions (`components/admin/admin-nav.ts`). */
export function AdminSidebarNav() {
  return (
    <div className="scrollbar-hidden flex-1 space-y-6 overflow-y-auto px-4">
      <div className="space-y-2">
        <RailLink to={ADMIN_NAV_OVERVIEW.to} label={ADMIN_NAV_OVERVIEW.label} icon={ADMIN_NAV_OVERVIEW.icon} exact={ADMIN_NAV_OVERVIEW.exact} />
      </div>
      {ADMIN_NAV_GROUPS.map((group) => (
        <div key={group.label} className="space-y-2">
          <p className="px-4 text-label-md uppercase tracking-wider text-on-surface-variant/70">{group.label}</p>
          {group.items.map((item) => (
            <RailLink key={item.to} to={item.to} label={item.label} icon={item.icon} />
          ))}
        </div>
      ))}
    </div>
  );
}
