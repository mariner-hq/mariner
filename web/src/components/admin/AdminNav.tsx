import { Link, useLocation } from "@tanstack/react-router";
import { Archive, CopyX, HardDrive, HeartPulse, Import, Inbox, LayoutDashboard, Library, Monitor, RefreshCw, ScanSearch, Settings, Share2, Users, Webhook } from "lucide-react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

const ADMIN_ITEMS = [
  { to: "/admin", label: strings.admin.title, icon: LayoutDashboard, exact: true },
  { to: "/admin/users", label: strings.admin.nav.users, icon: Users, exact: false },
  { to: "/admin/libraries", label: strings.admin.nav.libraries, icon: Library, exact: false },
  { to: "/admin/scan", label: strings.admin.nav.scan, icon: ScanSearch, exact: false },
  { to: "/admin/storage", label: strings.admin.nav.storage, icon: HardDrive, exact: false },
  { to: "/admin/backups", label: strings.admin.nav.backups, icon: Archive, exact: false },
  { to: "/admin/duplicates", label: strings.admin.nav.duplicates, icon: CopyX, exact: false },
  { to: "/admin/import", label: strings.admin.nav.import, icon: Import, exact: false },
  { to: "/admin/shares", label: strings.admin.nav.shares, icon: Share2, exact: false },
  { to: "/admin/requests", label: strings.admin.nav.requests, icon: Inbox, exact: false },
  { to: "/admin/webhooks", label: strings.settings.webhooks, icon: Webhook, exact: false },
  { to: "/admin/devices", label: strings.settings.devices, icon: Monitor, exact: false },
  { to: "/admin/health", label: strings.settings.health, icon: HeartPulse, exact: false },
  { to: "/admin/sync", label: strings.settings.sync, icon: RefreshCw, exact: false },
  { to: "/admin/settings", label: strings.settings.title, icon: Settings, exact: false },
] as const;

/** Sub-navigation for the admin section (10–12). */
export function AdminNav() {
  const { pathname } = useLocation();
  return (
    <nav className="scrollbar-hidden -mx-1 mb-8 flex gap-2 overflow-x-auto px-1 pb-1" aria-label={strings.admin.title}>
      {ADMIN_ITEMS.map(({ to, label, icon: Icon, exact }) => {
        const active = exact ? pathname === to : pathname === to || pathname.startsWith(`${to}/`);
        return (
          <Link
            key={to}
            to={to}
            className={cn(
              "flex shrink-0 items-center gap-2 rounded-full border px-4 py-1.5 text-label-md transition-colors",
              active
                ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                : "border-outline-variant text-on-surface-variant hover:text-on-surface",
            )}
          >
            <Icon className="h-4 w-4" aria-hidden="true" />
            {label}
          </Link>
        );
      })}
    </nav>
  );
}
