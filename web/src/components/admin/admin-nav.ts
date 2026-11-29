import {
  Archive,
  Clock,
  CopyX,
  HardDrive,
  HeartPulse,
  Import,
  Inbox,
  LayoutDashboard,
  Library,
  ListChecks,
  Monitor,
  Palette,
  RefreshCw,
  ScanSearch,
  Settings,
  Share2,
  Users,
  Webhook,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { strings } from "@/lib/strings";

export interface AdminNavItem {
  to: string;
  label: string;
  icon: LucideIcon;
  /** True when only the exact path matches (the Overview entry); all other
   *  items match by prefix so detail routes stay highlighted. */
  exact?: boolean;
}

/** Overview entry — sits above the grouped sections in the admin rail. */
export const ADMIN_NAV_OVERVIEW: AdminNavItem = {
  to: "/admin",
  label: strings.admin.nav.overview,
  icon: LayoutDashboard,
  exact: true,
};

/** Grouped admin destinations — the desktop rail's source of truth. The
 *  mobile pill bar derives its flat list from the same groups (below), so
 *  labels/icons/link targets can never drift between the two surfaces. */
export const ADMIN_NAV_GROUPS: { label: string; items: AdminNavItem[] }[] = [
  {
    label: strings.admin.navGroups.management,
    items: [
      { to: "/admin/users", label: strings.admin.nav.users, icon: Users },
      { to: "/admin/libraries", label: strings.admin.nav.libraries, icon: Library },
      { to: "/admin/scan", label: strings.admin.nav.scan, icon: ScanSearch },
    ],
  },
  {
    label: strings.admin.navGroups.content,
    items: [
      { to: "/admin/storage", label: strings.admin.nav.storage, icon: HardDrive },
      { to: "/admin/backups", label: strings.admin.nav.backups, icon: Archive },
      { to: "/admin/duplicates", label: strings.admin.nav.duplicates, icon: CopyX },
      { to: "/admin/health", label: strings.admin.nav.health, icon: HeartPulse },
      { to: "/admin/import", label: strings.admin.nav.import, icon: Import },
    ],
  },
  {
    label: strings.admin.navGroups.access,
    items: [
      { to: "/admin/shares", label: strings.admin.nav.shares, icon: Share2 },
      { to: "/admin/requests", label: strings.admin.nav.requests, icon: Inbox },
      { to: "/admin/webhooks", label: strings.settings.webhooks, icon: Webhook },
    ],
  },
  {
    label: strings.admin.navGroups.system,
    items: [
      { to: "/admin/devices", label: strings.settings.devices, icon: Monitor },
      { to: "/admin/tasks", label: strings.admin.nav.tasks, icon: Clock },
      { to: "/admin/queue", label: strings.admin.nav.queue, icon: ListChecks },
      { to: "/admin/sync", label: strings.settings.sync, icon: RefreshCw },
      { to: "/admin/appearance", label: strings.admin.nav.appearance, icon: Palette },
      { to: "/admin/settings", label: strings.settings.title, icon: Settings },
    ],
  },
];

/** Flat admin list for the mobile pill bar — one source, same items. */
export const ADMIN_NAV_ITEMS: AdminNavItem[] = [
  ADMIN_NAV_OVERVIEW,
  ...ADMIN_NAV_GROUPS.flatMap((group) => group.items),
];
