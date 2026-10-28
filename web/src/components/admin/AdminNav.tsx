import { Link, useLocation } from "@tanstack/react-router";
import { ADMIN_NAV_ITEMS } from "@/components/admin/admin-nav";
import { usePendingRequestCount } from "@/features/requests/hooks/use-admin-requests";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** Mobile admin pill bar (<lg) — on desktop the rail carries the grouped
 *  admin navigation, so this strip only renders on phones/tablets. Same
 *  items as the rail (`components/admin/admin-nav.ts`). */
export function AdminNav({ className }: { className?: string }) {
  const { pathname } = useLocation();
  const { data: pendingRequests = 0 } = usePendingRequestCount();
  return (
    <nav
      className={cn("scrollbar-hidden -mx-1 mb-6 flex gap-2 overflow-x-auto px-1 pb-1", className)}
      aria-label={strings.admin.title}
    >
      {ADMIN_NAV_ITEMS.map(({ to, label, icon: Icon, exact }) => {
        const active = exact ? pathname === to : pathname === to || pathname.startsWith(`${to}/`);
        return (
          <Link
            key={to}
            to={to}
            aria-label={
              to === "/admin/requests" && pendingRequests > 0
                ? `${label} (${pendingRequests})`
                : undefined
            }
            className={cn(
              "flex shrink-0 items-center gap-2 rounded-full border px-4 py-1.5 text-label-md transition-colors",
              active
                ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                : "border-outline-variant text-on-surface-variant hover:text-on-surface",
            )}
          >
            <Icon className="h-4 w-4" aria-hidden="true" />
            {label}
            {to === "/admin/requests" && pendingRequests > 0 && (
              <span
                aria-hidden="true"
                className="rounded-full bg-accent-sea-glass px-1.5 text-[10px] font-semibold text-on-primary"
              >
                {pendingRequests > 99 ? "99+" : pendingRequests}
              </span>
            )}
          </Link>
        );
      })}
    </nav>
  );
}
