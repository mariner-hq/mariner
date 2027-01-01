import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { AdminStoragePage } from "@/pages/admin/AdminStoragePage";
import { formatBytes } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type StorageResponse = components["schemas"]["StorageResponse"];
type AdminDownloadResponse = components["schemas"]["AdminDownloadResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const storageGetMock = mocks("system.storage.get");
const downloadsGetMock = mocks("downloads.admin.list.get");
const downloadsDeleteMock = mocks("downloads.admin.deleteById.delete");

const STORAGE: StorageResponse = {
  libraries: [{ library_id: "lib-1", name: "Movies", item_count: 10, present_bytes: 1_000, missing_count: 2, library_type: "movie" }],
  caches: [{ name: "downloads", path: "/var/lib/mariner/downloads", bytes: 500 }],
  data_dir: { path: "/var/lib/mariner", total_bytes: 100_000, free_bytes: 40_000, used_bytes: 60_000 },
  total_present_bytes: 1_000,
  total_missing_items: 2,
};

const DOWNLOADS: AdminDownloadResponse[] = [
  {
    id: "dl-1",
    item_id: "item-1",
    title: "Example Title",
    size: 2_000,
    file_exists: true,
    status: "ready",
    created_at: 1_700_000_000,
    expires_at: 1_800_000_000,
    user_id: "u-1",
    username: "ahmed",
    device_id: "dev-1",
    device_label: "Chrome · Linux",
    estimated_bytes: 4_000_000,
    ready: true,
    tier_name: "1080p",
    container: "mp4",
    video_codec: "h264",
  },
];

function renderAdminStorage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const storageRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/storage", component: AdminStoragePage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([storageRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/storage"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  storageGetMock.mockReset();
  downloadsGetMock.mockReset();
  downloadsDeleteMock.mockReset();
});

describe("AdminStoragePage", () => {
  it("renders the per-library usage, cache, data-dir, and downloads sections", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: DOWNLOADS, offset: 0, limit: 20, has_more: false }));
    renderAdminStorage();

    expect(await screen.findByRole("heading", { name: strings.admin.storage.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.storageReal.perLibrary)).toBeInTheDocument();
    expect(screen.getByText("Movies")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.storageReal.cache)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.storageReal.dataDir)).toBeInTheDocument();
    expect(screen.getByText("/var/lib/mariner")).toHaveAttribute("dir", "ltr");
    expect(screen.getByText("/var/lib/mariner/downloads")).toHaveAttribute("dir", "ltr");
    expect(screen.getByText(strings.admin.storageReal.downloads)).toBeInTheDocument();
    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("ahmed")).toBeInTheDocument();
  });

  it("shows the migration note instead of the old simulator", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: [], offset: 0, limit: 20, has_more: false }));
    renderAdminStorage();

    expect(await screen.findByText(strings.admin.storageReal.migrationNote)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.admin.storage.runCheck })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.admin.storage.migrate })).not.toBeInTheDocument();
  });

  it("shows the data-dir free space and the missing count caption", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: [], offset: 0, limit: 20, has_more: false }));
    renderAdminStorage();

    expect(await screen.findByText(`${strings.admin.storageReal.free}: ${formatBytes(40_000)}`)).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.storageReal.missing}: 2`)).toBeInTheDocument();
  });

  it("deletes an admin download through the endpoint", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: DOWNLOADS, offset: 0, limit: 20, has_more: false }));
    downloadsDeleteMock.mockResolvedValue(apiOk(undefined));
    renderAdminStorage();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.storageReal.deleteDownload }));
    fireEvent.click(
      within(await screen.findByRole("dialog")).getByRole("button", {
        name: strings.admin.storageReal.deleteDownload,
      }),
    );

    await waitFor(() => expect(downloadsDeleteMock).toHaveBeenCalledWith("dl-1"));
  });

  it("badges downloads whose cache file is missing", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: [{ ...DOWNLOADS[0], file_exists: false }], offset: 0, limit: 20, has_more: false }));
    renderAdminStorage();

    expect(await screen.findByText(strings.admin.storageReal.fileMissing)).toBeInTheDocument();
  });

  it("shows Preparing, not File missing, while a copy is still being prepared", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(
      apiOk({ items: [
        {
          ...DOWNLOADS[0],
          ready: false,
          status: "preparing",
          size: null,
          file_exists: false,
        },
      ], offset: 0, limit: 20, has_more: false }),
    );
    renderAdminStorage();

    expect(
      await screen.findByText(strings.downloads.statusLabels.preparing),
    ).toBeInTheDocument();
    expect(screen.queryByText(strings.admin.storageReal.fileMissing)).not.toBeInTheDocument();
  });

  it("renders a never-expiring download as Never", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: [{ ...DOWNLOADS[0], expires_at: null }], offset: 0, limit: 20, has_more: false }));
    renderAdminStorage();

    expect(await screen.findByText(strings.admin.storageReal.never)).toBeInTheDocument();
  });

  it("shows the inline retry surface when the downloads query fails", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue({
      data: undefined,
      error: { code: "internal", message: "database unavailable" },
      response: new Response(),
    });
    renderAdminStorage();

    expect(await screen.findByText(strings.admin.storageReal.downloads)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
    // The failure must not fall through to the "no downloads" empty state.
    expect(screen.queryByText(strings.admin.storageReal.noDownloads)).not.toBeInTheDocument();
  });

  it("surfaces a delete-download failure as an alert", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));
    downloadsGetMock.mockResolvedValue(apiOk({ items: DOWNLOADS, offset: 0, limit: 20, has_more: false }));
    downloadsDeleteMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "download not found" },
      response: new Response(),
    });
    renderAdminStorage();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.storageReal.deleteDownload }));
    fireEvent.click(
      within(await screen.findByRole("dialog")).getByRole("button", {
        name: strings.admin.storageReal.deleteDownload,
      }),
    );

    const dialog = screen.getByRole("dialog");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("download not found");
    downloadsDeleteMock.mockResolvedValue({ response: new Response(null, { status: 204 }) });
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.storageReal.deleteDownload }));
    await waitFor(() => expect(dialog).not.toBeInTheDocument());
    expect(downloadsDeleteMock).toHaveBeenLastCalledWith(DOWNLOADS[0]?.id);
  });
});
