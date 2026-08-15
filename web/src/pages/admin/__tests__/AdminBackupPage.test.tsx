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
import { AdminBackupPage } from "@/pages/admin/AdminBackupPage";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type BackupResponse = components["schemas"]["BackupResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("backups.list.get");
const listPostMock = mocks("backups.list.post");
const deleteMock = mocks("backups.deleteById.delete");
const restoreMock = mocks("backups.restore.post");

const BACKUP: BackupResponse = {
  id: "backup-1",
  file_name: "mariner-2026-08-15.sqlite.gz",
  size_bytes: 4_096,
  created_at: 1_700_000_000,
  created_by: "admin",
};

function renderAdminBackup() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const backupRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/backups", component: AdminBackupPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([backupRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/backups"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  deleteMock.mockReset();
  restoreMock.mockReset();
});

describe("AdminBackupPage", () => {
  it("renders the empty state when no backups exist", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    renderAdminBackup();

    expect(await screen.findByRole("heading", { name: strings.admin.backupsReal.empty })).toBeInTheDocument();
    expect(screen.getByText(strings.admin.backupsReal.emptyBody)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.backupsReal.create })).toBeInTheDocument();
  });

  it("lists the backup rows with an anchored download link", async () => {
    listGetMock.mockResolvedValue(apiOk([BACKUP]));
    renderAdminBackup();

    expect(await screen.findByText(BACKUP.file_name)).toBeInTheDocument();
    expect(screen.getByText("admin")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: strings.admin.backupsReal.download })).toHaveAttribute("href", `/api/v1/backups/${BACKUP.id}`);
  });

  it("creates a backup through the endpoint", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    listPostMock.mockResolvedValue(apiOk(BACKUP));
    renderAdminBackup();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.backupsReal.create }));

    await waitFor(() => expect(listPostMock).toHaveBeenCalledTimes(1));
  });

  it("confirms a restore and shows the server-provided restart banner", async () => {
    listGetMock.mockResolvedValue(apiOk([BACKUP]));
    restoreMock.mockResolvedValue(apiOk({ restart_required: true, message: "restore will be applied on the next restart" }));
    renderAdminBackup();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.backupsReal.restore }));

    const dialog = screen.getByRole("dialog", { name: strings.admin.backupsReal.restoreTitle });
    expect(within(dialog).getByText(strings.admin.backupsReal.restoreBody)).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.backupsReal.restore }));

    await waitFor(() => expect(restoreMock).toHaveBeenCalledWith("backup-1"));
    expect(await screen.findByText("restore will be applied on the next restart")).toBeInTheDocument();
  });

  it("confirms a delete before removing a backup", async () => {
    listGetMock.mockResolvedValue(apiOk([BACKUP]));
    deleteMock.mockResolvedValue(apiOk(undefined));
    renderAdminBackup();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.backupsReal.delete }));

    const dialog = screen.getByRole("dialog", { name: `${strings.admin.backupsReal.delete} ${BACKUP.file_name}?` });
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.backupsReal.delete }));

    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("backup-1"));
  });
});
