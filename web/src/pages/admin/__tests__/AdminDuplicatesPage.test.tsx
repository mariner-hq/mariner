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
const removeMock = mocks("items.deleteById.delete");

const GROUPS: DuplicateGroupResponse[] = [
  {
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
  removeMock.mockReset();
});

describe("AdminDuplicatesPage", () => {
  it("renders duplicate groups with size, item count, and per-item remove actions", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    renderAdminDuplicates();

    expect(await screen.findByRole("heading", { name: strings.admin.duplicates.title })).toBeInTheDocument();
    expect(await screen.findByText(`${strings.admin.duplicatesReal.size} ${formatBytes(5_000_000_000)}`)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.duplicatesReal.items(2))).toBeInTheDocument();
    expect(screen.getAllByText("Example Title").length).toBe(2);
    expect(screen.getAllByRole("button", { name: strings.admin.duplicatesReal.remove }).length).toBe(2);
  });

  it("dismisses a group locally with Keep", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    renderAdminDuplicates();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.duplicatesReal.keep }));

    expect(await screen.findByText(strings.admin.duplicatesReal.empty)).toBeInTheDocument();
  });

  it("shows the empty state when no duplicate groups exist", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk([]));
    renderAdminDuplicates();

    expect(await screen.findByText(strings.admin.duplicatesReal.empty)).toBeInTheDocument();
  });

  it("confirms removing an item and calls the delete endpoint with its id", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    removeMock.mockResolvedValue(apiOk(undefined));
    renderAdminDuplicates();

    fireEvent.click((await screen.findAllByRole("button", { name: strings.admin.duplicatesReal.remove }))[0]);

    const dialog = screen.getByRole("dialog", { name: strings.admin.duplicatesReal.removeTitle });
    expect(within(dialog).getByText(strings.admin.duplicatesReal.removeBody)).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.duplicatesReal.remove }));

    await waitFor(() => expect(removeMock).toHaveBeenCalledWith("item-1"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("surfaces a remove failure in the dialog and keeps it open", async () => {
    duplicatesGetMock.mockResolvedValue(apiOk(GROUPS));
    removeMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "item not found" },
      response: new Response(),
    });
    renderAdminDuplicates();

    fireEvent.click((await screen.findAllByRole("button", { name: strings.admin.duplicatesReal.remove }))[0]);
    fireEvent.click(within(screen.getByRole("dialog", { name: strings.admin.duplicatesReal.removeTitle })).getByRole("button", { name: strings.admin.duplicatesReal.remove }));

    expect(await screen.findByRole("alert")).toHaveTextContent("item not found");
    expect(screen.getByRole("dialog", { name: strings.admin.duplicatesReal.removeTitle })).toBeInTheDocument();
  });
});
