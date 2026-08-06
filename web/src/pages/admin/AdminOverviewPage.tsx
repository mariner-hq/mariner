import { Link } from "@tanstack/react-router";
import { Archive, CopyX, HardDrive, Import, Library, ScanSearch, Users } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { strings } from "@/lib/strings";

const TILES = [
  { to: "/admin/users", title: strings.admin.overview.users, body: strings.admin.overview.usersBody, icon: Users },
  { to: "/admin/libraries", title: strings.admin.overview.libraries, body: strings.admin.overview.librariesBody, icon: Library },
  { to: "/admin/scan", title: strings.admin.overview.scan, body: strings.admin.overview.scanBody, icon: ScanSearch },
  { to: "/admin/storage", title: strings.admin.overview.storage, body: strings.admin.overview.storageBody, icon: HardDrive },
  { to: "/admin/backups", title: strings.admin.overview.backups, body: strings.admin.overview.backupsBody, icon: Archive },
  { to: "/admin/duplicates", title: strings.admin.overview.duplicates, body: strings.admin.overview.duplicatesBody, icon: CopyX },
  { to: "/admin/import", title: strings.admin.overview.import, body: strings.admin.overview.importBody, icon: Import },
] as const;

/** Admin hub — tiles into each management surface (10/11/12 entry). */
export function AdminOverviewPage() {
  return (
    <AdminPageLayout title={strings.admin.title} body={strings.admin.overview.body}>
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {TILES.map(({ to, title, body, icon: Icon }) => (
          <Link
            key={to}
            to={to}
            className="group flex flex-col gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-5 transition-all duration-200 hover:-translate-y-0.5 hover:shadow-lg"
          >
            <span className="flex h-12 w-12 items-center justify-center rounded-lg bg-secondary-container text-on-secondary-container transition-colors group-hover:bg-accent-sea-glass/15 group-hover:text-accent-sea-glass">
              <Icon className="h-6 w-6" aria-hidden="true" />
            </span>
            <span>
              <span className="block font-medium text-on-surface">{title}</span>
              <span className="mt-1 block text-sm text-on-surface-variant">{body}</span>
            </span>
          </Link>
        ))}
      </div>
    </AdminPageLayout>
  );
}
