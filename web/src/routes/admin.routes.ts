import { createRoute } from "@tanstack/react-router";
import { shellRoute } from "./layout.routes";
import { isRequestFilter, type RequestFilter } from "@/lib/constants";
import { AdminOverviewPage } from "@/pages/admin/AdminOverviewPage";
import { AdminUsersPage } from "@/pages/admin/AdminUsersPage";
import { AdminUserDetailPage } from "@/pages/admin/AdminUserDetailPage";
import { AdminLibrariesPage } from "@/pages/admin/AdminLibrariesPage";
import { AdminLibraryFormPage } from "@/pages/admin/AdminLibraryFormPage";
import { AdminScanPage } from "@/pages/admin/AdminScanPage";
import { AdminStoragePage } from "@/pages/admin/AdminStoragePage";
import { AdminBackupPage } from "@/pages/admin/AdminBackupPage";
import { AdminDuplicatesPage } from "@/pages/admin/AdminDuplicatesPage";
import { AdminImportPage } from "@/pages/admin/AdminImportPage";
import { SettingsPage } from "@/pages/admin/SettingsPage";
import { SettingsSimplePage } from "@/pages/admin/SettingsSimplePage";
import { AdminWebhooksPage } from "@/pages/admin/AdminWebhooksPage";
import { AdminDevicesPage } from "@/pages/admin/AdminDevicesPage";
import { AdminScheduledTasksPage } from "@/pages/admin/AdminScheduledTasksPage";
import { AdminHealthPage } from "@/pages/admin/AdminHealthPage";
import { AdminSyncPage } from "@/pages/admin/AdminSyncPage";
import { AdminSharesPage } from "@/pages/admin/AdminSharesPage";
import { AdminRequestsPage } from "@/pages/admin/AdminRequestsPage";

// Admin area (designs areas 10-12: users & parental, libraries & storage,
// settings, webhooks, devices, shares, requests) — backend-gated.
// Eagerly imported (intentional deviation from §8's code-split
// default): each admin page renders its own shaped `PageSkeleton` while its
// data loads, and an eager import removes the chunk-load Suspense fallback
// that previously flashed a second, generic skeleton on top of it. The player
// route stays lazy (full-screen, root Suspense fallback).
export const adminRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin",
  component: AdminOverviewPage,
});

export const adminUsersRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/users",
  component: AdminUsersPage,
});

export const adminUserDetailRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/users/$id",
  component: AdminUserDetailPage,
});

export const adminLibrariesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/libraries",
  component: AdminLibrariesPage,
});

export const adminLibraryFormRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/libraries/new",
  validateSearch: (search: Record<string, unknown>) => ({
    library: typeof search.library === "string" ? search.library : undefined,
  }),
  component: AdminLibraryFormPage,
});

export const adminScanRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/scan",
  // Deep-linkable schedule target: /admin/scan?library={id}&schedule=1
  // auto-opens that library's schedule dialog (Libraries page button).
  validateSearch: (search: Record<string, unknown>) => ({
    library: typeof search.library === "string" ? search.library : undefined,
    // Search params are plain strings and validateSearch runs twice
    // (raw then already-validated) — accept every form `?schedule=1` can take
    // so the validator is idempotent.
    schedule:
      search.schedule === "1" ||
      search.schedule === "true" ||
      search.schedule === 1 ||
      search.schedule === true,
  }),
  component: AdminScanPage,
});

export const adminStorageRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/storage",
  component: AdminStoragePage,
});

export const adminBackupRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/backups",
  component: AdminBackupPage,
});

export const adminDuplicatesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/duplicates",
  component: AdminDuplicatesPage,
});

export const adminImportRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/import",
  component: AdminImportPage,
});

export const settingsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/settings",
  component: SettingsPage,
});

export const settingsSimpleRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/settings/simple",
  component: SettingsSimplePage,
});

export const adminWebhooksRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/webhooks",
  component: AdminWebhooksPage,
});

export const adminDevicesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/devices",
  component: AdminDevicesPage,
});

export const adminTasksRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/tasks",
  component: AdminScheduledTasksPage,
});

export const adminHealthRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/health",
  component: AdminHealthPage,
});

export const adminSyncRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/sync",
  component: AdminSyncPage,
});

export const adminSharesRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/shares",
  component: AdminSharesPage,
});

export const adminRequestsRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/admin/requests",
  validateSearch: (search: Record<string, unknown>): { filter: RequestFilter } => ({
    filter: isRequestFilter(search.filter) ? search.filter : "all",
  }),
  component: AdminRequestsPage,
});
