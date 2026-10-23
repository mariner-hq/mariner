import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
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
import { AdminDuplicatesPage } from "@/pages/admin/AdminDuplicatesPage";
import { formatBytes } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type DuplicateGroupResponse = components["schemas"]["DuplicateGroupResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const duplicatesGetMock = mocks("admin.duplicates.get");
const resolvedGetMock = mocks("admin.duplicates.resolved.get");
const resolveMock = mocks("admin.duplicates.resolve.post");
const undoMock = mocks("admin.duplicates.undo.post");

const GROUPS: DuplicateGroupResponse[] = [
  {
    group_key: "identity:tmdb:603",
    reason: "identity",
    duration_seconds: 3_600,
    item_count: 2,
    size: 5_000_000_000,
    items: [
      { id: "item-1", library_name: "Movies", path: "/media/movies/Example Title.mkv", title: "Example Title", size: 5_000_000_000 },
      { id: "item-2", library_name: "Movies", path: "/media/movies/Example Title (1).mkv", title: "Example Title", size: 5_000_000_000 },
    ],
  },
];

function renderAdminDuplicates() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const duplicatesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/duplicates", component: AdminDuplicatesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([duplicatesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/duplicates"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  duplicatesGetMock.mockReset();
  resolvedGetMock.mockReset();
  resolveMock.mockReset();
  undoMock.mockReset();
  resolvedGetMock.mockResolvedValue(apiOk([]));
});

describe("AdminDuplicatesPage", () => {
  it("renders duplicate groups with the reason, size, and item count", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    renderAdminDuplicates();

    expect(await screen.findByRole("heading", { name: strings.admin.duplicates.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.admin.duplicatesReal.reasonIdentity)).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.duplicatesReal.size} ${formatBytes(5_000_000_000)}`)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.duplicatesReal.items(2))).toBeInTheDocument();
    expect(screen.getAllByText("Example Title").length).toBe(2);
    expect(screen.getByRole("button", { name: strings.admin.duplicatesReal.resolve })).toBeInTheDocument();
  });

  it("acknowledges a group and dismisses it for good", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    resolveMock.mockResolvedValue(
      apiOk({ group_key: "identity:tmdb:603", action: "acknowledge", resolved_by: "admin", resolved_at: 5 }),
    );
    renderAdminDuplicates();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.duplicatesReal.resolve }));
    fireEvent.click(await screen.findByRole("button", { name: strings.admin.duplicatesReal.keepAll }));

    await waitFor(() =>
      expect(resolveMock).toHaveBeenCalledWith({
        group_key: "identity:tmdb:603",
        action: "acknowledge",
        item_ids: [],
      }),
    );
  });

  it("removes the selected members through the resolve action", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    resolveMock.mockResolvedValue(
      apiOk({ group_key: "identity:tmdb:603", action: "remove", resolved_by: "admin", resolved_at: 5 }),
    );
    renderAdminDuplicates();

    const boxes = await screen.findAllByRole("checkbox", { name: "Example Title" });
    fireEvent.click(boxes[0]);
    fireEvent.click(boxes[1]);
    fireEvent.click(screen.getByRole("button", { name: strings.admin.duplicatesReal.resolve }));
    fireEvent.click(
      await screen.findByRole("button", {
        name: strings.admin.duplicatesReal.removeSelected(2),
      }),
    );

    await waitFor(() =>
      expect(resolveMock).toHaveBeenCalledWith({
        group_key: "identity:tmdb:603",
        action: "remove",
        item_ids: ["item-1", "item-2"],
      }),
    );
  });

  it("shows the empty state when no duplicate groups exist", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk([]));
    renderAdminDuplicates();

    expect(await screen.findByText(strings.admin.duplicatesReal.empty)).toBeInTheDocument();
  });

  it("lists resolved groups and undoes one", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk([]));
    resolvedGetMock.mockResolvedValue(
      apiOk([{ group_key: "size:100:200", action: "acknowledge", resolved_by: "admin", resolved_at: 7 }]),
    );
    undoMock.mockResolvedValue(apiOk(undefined));
    renderAdminDuplicates();

    expect(await screen.findByText(/Resolved \(1\)/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.admin.duplicatesReal.undo }));

    await waitFor(() => expect(undoMock).toHaveBeenCalledWith({ group_key: "size:100:200" }));
  });
});
