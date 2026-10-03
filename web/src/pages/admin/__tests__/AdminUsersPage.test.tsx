import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminUsersPage } from "@/pages/admin/AdminUsersPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("users.list.get");
const createMock = mocks("users.list.post");
const deleteMock = mocks("users.deleteById.delete");
const meGetMock = mocks("auth.me.get");

const ALICE = {
  id: "u-1",
  username: "alice",
  display_name: "Alice",
  is_admin: true,
  profile: {
    id: "p-1",
    display_name: "Alice",
    kind: "standard",
    avatar_key: null,
    max_content_rating: null,
    created_at: 0,
    updated_at: 0,
  },
  created_at: 0,
  updated_at: 0,
};
const BOB = {
  id: "u-2",
  username: "bob",
  display_name: null,
  is_admin: false,
  profile: {
    id: "p-2",
    display_name: "bob",
    kind: "kid",
    avatar_key: "12",
    max_content_rating: "PG-13",
    created_at: 1,
    updated_at: 1,
  },
  created_at: 1,
  updated_at: 1,
};

function renderAdminUsers() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const usersRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/users", component: AdminUsersPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([usersRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/users"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listGetMock.mockReset();
  createMock.mockReset();
  deleteMock.mockReset();
  meGetMock.mockReset();
  meGetMock.mockResolvedValue(apiOk(ALICE));
});

describe("AdminUsersPage", () => {
  it("lists users with their roles and content limits", async () => {
    listGetMock.mockResolvedValue(apiOk([ALICE, BOB]));

    renderAdminUsers();

    expect(await screen.findByText("Alice")).toBeInTheDocument();
    expect(screen.getByText("@alice")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.users.standard)).toBeInTheDocument();
    // "Admin" also labels the nav link — the badge is one of the matches.
    expect(screen.getAllByText(strings.admin.users.admin).length).toBeGreaterThan(0);
    expect(screen.getByText(strings.admin.users.unrestricted)).toBeInTheDocument();
    expect(screen.getByText("PG-13")).toBeInTheDocument();
  });

  it("opens the add-user dialog", async () => {
    listGetMock.mockResolvedValue(apiOk([ALICE]));

    renderAdminUsers();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.users.addUser }));
    expect(screen.getByRole("dialog", { name: strings.admin.users.newUserTitle })).toBeInTheDocument();
  });

  it("creates a user through the dialog", async () => {
    listGetMock.mockResolvedValue(apiOk([ALICE]));
    createMock.mockResolvedValue(apiOk(BOB));

    renderAdminUsers();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.users.addUser }));
    fireEvent.change(screen.getByLabelText(strings.auth.username), { target: { value: "bob" } });
    fireEvent.change(screen.getByLabelText(strings.admin.users.password), { target: { value: "secret123" } });
    fireEvent.change(screen.getByLabelText(strings.admin.users.displayName), { target: { value: "Bobby" } });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.create }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({
        username: "bob",
        password: "secret123",
        display_name: "Bobby",
        is_admin: false,
        kind: "standard",
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("disables delete for the signed-in admin (delete-self guard)", async () => {
    listGetMock.mockResolvedValue(apiOk([ALICE, BOB]));

    renderAdminUsers();

    await screen.findByText("Alice");
    expect(screen.getByRole("button", { name: `${strings.admin.users.delete} alice` })).toBeDisabled();
    expect(screen.getByRole("button", { name: `${strings.admin.users.delete} bob` })).toBeEnabled();
  });

  it("confirms deletion before removing a user", async () => {
    listGetMock.mockResolvedValue(apiOk([ALICE, BOB]));
    deleteMock.mockResolvedValue(apiOk(undefined));

    renderAdminUsers();
    await screen.findByText("Alice");

    fireEvent.click(screen.getByRole("button", { name: `${strings.admin.users.delete} bob` }));
    expect(screen.getByRole("dialog", { name: strings.admin.users.deleteUserTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.admin.users.deleteUserBody)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.delete }));
    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("u-2"));
  });

  it("surfaces a server rejection when deleting a user (hardened 409 path)", async () => {
    listGetMock.mockResolvedValue(apiOk([ALICE, BOB]));
    deleteMock.mockRejectedValue({ code: "conflict", message: "cannot delete the last admin" });

    renderAdminUsers();
    await screen.findByText("Alice");

    fireEvent.click(screen.getByRole("button", { name: `${strings.admin.users.delete} bob` }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.users.delete }));

    // The client-side delete-self guard is UX, not the only defense — the
    // server also refuses (409) and the page surfaces it.
    expect(await screen.findByRole("alert")).toHaveTextContent(strings.admin.users.errorSaving);
    expect(screen.getByRole("dialog", { name: strings.admin.users.deleteUserTitle })).toBeInTheDocument();
  });

  it("renders the empty state when no users exist", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    renderAdminUsers();

    expect(await screen.findByText(strings.admin.users.emptyTitle)).toBeInTheDocument();
  });
});
