import { createRoute } from "@tanstack/react-router";
import { lazyPage } from "@/lib/lazy";
import { shellRoute } from "./layout.routes";
import { isRequestFilter, type RequestFilter } from "@/lib/constants";

// Admin area (designs areas 10-12: users & parental, libraries & storage,
// settings, webhooks, devices, shares, requests) — backend-gated (MAR-034).
// The whole flow is lazy-loaded (ADR-033 §8): it's the largest chunk, and
// admins are a small fraction of traffic.

const AdminOverviewPage = lazyPage(() => import("@/pages/admin/AdminOverviewPage").then((m) => ({ default: m.AdminOverviewPage })));
const AdminUsersPage = lazyPage(() => import("@/pages/admin/AdminUsersPage").then((m) => ({ default: m.AdminUsersPage })));
const AdminUserDetailPage = lazyPage(() => import("@/pages/admin/AdminUserDetailPage").then((m) => ({ default: m.AdminUserDetailPage })));
const AdminLibrariesPage = lazyPage(() => import("@/pages/admin/AdminLibrariesPage").then((m) => ({ default: m.AdminLibrariesPage })));
const AdminLibraryFormPage = lazyPage(() => import("@/pages/admin/AdminLibraryFormPage").then((m) => ({ default: m.AdminLibraryFormPage })));
const AdminScanPage = lazyPage(() => import("@/pages/admin/AdminScanPage").then((m) => ({ default: m.AdminScanPage })));
const AdminStoragePage = lazyPage(() => import("@/pages/admin/AdminStoragePage").then((m) => ({ default: m.AdminStoragePage })));
const AdminBackupPage = lazyPage(() => import("@/pages/admin/AdminBackupPage").then((m) => ({ default: m.AdminBackupPage })));
const AdminDuplicatesPage = lazyPage(() => import("@/pages/admin/AdminDuplicatesPage").then((m) => ({ default: m.AdminDuplicatesPage })));
const AdminImportPage = lazyPage(() => import("@/pages/admin/AdminImportPage").then((m) => ({ default: m.AdminImportPage })));
const SettingsPage = lazyPage(() => import("@/pages/admin/SettingsPage").then((m) => ({ default: m.SettingsPage })));
const AdminWebhooksPage = lazyPage(() => import("@/pages/admin/AdminWebhooksPage").then((m) => ({ default: m.AdminWebhooksPage })));
const AdminDevicesPage = lazyPage(() => import("@/pages/admin/AdminDevicesPage").then((m) => ({ default: m.AdminDevicesPage })));
const AdminHealthPage = lazyPage(() => import("@/pages/admin/AdminHealthPage").then((m) => ({ default: m.AdminHealthPage })));
const AdminSyncPage = lazyPage(() => import("@/pages/admin/AdminSyncPage").then((m) => ({ default: m.AdminSyncPage })));
const AdminSharesPage = lazyPage(() => import("@/pages/admin/AdminSharesPage").then((m) => ({ default: m.AdminSharesPage })));
const AdminRequestsPage = lazyPage(() => import("@/pages/admin/AdminRequestsPage").then((m) => ({ default: m.AdminRequestsPage })));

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
    // The default search parser turns `?schedule=1` into the number 1, and
    // validateSearch runs twice (raw then already-validated) — accept all
    // three forms so the validator is idempotent.
    schedule: search.schedule === 1 || search.schedule === "1" || search.schedule === true,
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
