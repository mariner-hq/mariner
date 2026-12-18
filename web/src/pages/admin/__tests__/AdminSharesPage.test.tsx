import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary, makeMovieEntry } from "@/test/factories";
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
import { AdminSharesPage } from "@/pages/admin/AdminSharesPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("share_tokens.list.get");
const createMock = mocks("share_tokens.list.post");
const revokeMock = mocks("share_tokens.deleteById.delete");
const librariesListMock = mocks("libraries.list.get");
const libraryItemsMock = mocks("libraries.items.get");

type ShareTokenResponse = components["schemas"]["ShareTokenResponse"];

function makeToken(overrides: Partial<ShareTokenResponse>): ShareTokenResponse {
  return {
    id: "id-1",
    scope_type: "library",
    created_by: "u-1",
    created_at: 1,
    library_id: "lib-1",
    item_id: null,
    expires_at: null,
    revoked_at: null,
    ...overrides,
  };
}

function renderShares() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const sharesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/shares", component: AdminSharesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([sharesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/shares"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listGetMock.mockReset();
  createMock.mockReset();
  revokeMock.mockReset();
  librariesListMock.mockReset();
  libraryItemsMock.mockReset();
});

describe("AdminSharesPage", () => {
  it("lists share tokens with statuses derived from the response rows", async () => {
    const now = Math.floor(Date.now() / 1000);
    listGetMock.mockResolvedValue(
      apiOk([
        makeToken({ id: "id-1", scope_type: "library", library_id: "lib-1" }),
        makeToken({
          id: "id-2",
          scope_type: "item",
          library_id: null,
          item_id: "item-1",
          expires_at: now - 60,
        }),
        makeToken({ id: "id-3", scope_type: "library", revoked_at: 5 }),
      ]),
    );
    librariesListMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1", name: "Movies" })]));

    renderShares();

    // Both library-scoped tokens resolve their target against the library list.
    expect(await screen.findAllByText("Movies")).toHaveLength(2);
    // Item-scope target falls back to the raw item id — never fabricated copy.
    expect(screen.getByText("item-1")).toBeInTheDocument();
    expect(screen.getByText(strings.guest.active(1))).toBeInTheDocument();
    expect(screen.getAllByText(strings.admin.shares.active)).toHaveLength(1);
    expect(screen.getByText(strings.admin.shares.expired)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.shares.revoked)).toBeInTheDocument();
    // tok-1 and tok-3 are both never-expiring.
    expect(screen.getAllByText(strings.admin.shares.never)).toHaveLength(2);
  });

  it("renders the empty state when no tokens exist", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    librariesListMock.mockResolvedValue(apiOk([]));

    renderShares();

    expect(await screen.findByText(strings.admin.shares.empty)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.shares.emptyBody)).toBeInTheDocument();
  });

  it("creates a library-scoped token with an expiry and shows the created link", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    librariesListMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1", name: "Movies" })]));
    createMock.mockResolvedValue(apiOk(makeToken({ id: "id-new", token: "tok-new" })));

    renderShares();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.shares.create }));
    const dialog = await screen.findByRole("dialog", { name: strings.admin.shares.create });

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.shares.days7 }));
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.shares.create }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({
        scope_type: "library",
        scope_id: "lib-1",
        expires_in_seconds: 7 * 24 * 3600,
      }),
    );

    const link = `${window.location.origin}/share/tok-new`;
    expect(await within(dialog).findByText(link)).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: strings.admin.shares.copyLink })).toBeInTheDocument();
  });

  it("copies the created link to the clipboard", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    librariesListMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1", name: "Movies" })]));
    createMock.mockResolvedValue(apiOk(makeToken({ id: "id-new", token: "tok-new" })));
    const writeTextMock = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText: writeTextMock }, configurable: true });

    renderShares();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.shares.create }));
    const dialog = await screen.findByRole("dialog", { name: strings.admin.shares.create });
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.shares.create }));
    const copyButton = await within(dialog).findByRole("button", { name: strings.admin.shares.copyLink });

    fireEvent.click(copyButton);

    await waitFor(() =>
      expect(writeTextMock).toHaveBeenCalledWith(`${window.location.origin}/share/tok-new`),
    );
    expect(await within(dialog).findByRole("button", { name: strings.admin.shares.copied })).toBeInTheDocument();
  });

  it("creates an item-scoped token from the library's items", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    librariesListMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1", name: "Movies" })]));
    libraryItemsMock.mockResolvedValue(
      apiOk({ items: [makeMovieEntry({ id: "item-1", title: "Example Title" })], total: 1, offset: 0, limit: 100 }),
    );
    createMock.mockResolvedValue(
      apiOk(makeToken({ id: "id-item", token: "tok-item", scope_type: "item", library_id: null, item_id: "item-1" })),
    );

    renderShares();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.shares.create }));
    const dialog = await screen.findByRole("dialog", { name: strings.admin.shares.create });

    fireEvent.change(within(dialog).getByLabelText(strings.admin.shares.scope), { target: { value: "item" } });
    // Wait for the library's items to load before touching the (disabled)
    // picker — it only enables once the items query resolves.
    await within(dialog).findByRole("option", { name: "Example Title" });
    const itemSelect = within(dialog).getByLabelText(strings.admin.shares.item);
    expect(itemSelect).toBeEnabled();
    fireEvent.change(itemSelect, { target: { value: "item-1" } });
    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.shares.create }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({
        scope_type: "item",
        scope_id: "item-1",
        expires_in_seconds: null,
      }),
    );
  });

  it("confirms revocation before deleting a token", async () => {
    listGetMock.mockResolvedValue(apiOk([makeToken({ id: "id-1" })]));
    librariesListMock.mockResolvedValue(apiOk([makeLibrary({ id: "lib-1", name: "Movies" })]));
    revokeMock.mockResolvedValue(apiOk(undefined));

    renderShares();

    await screen.findByText("Movies");
    fireEvent.click(screen.getByRole("button", { name: `${strings.admin.shares.revoke} Movies` }));
    expect(screen.getByRole("dialog", { name: strings.admin.shares.revokeTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.admin.shares.revokeBody)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.shares.revoke }));
    await waitFor(() => expect(revokeMock).toHaveBeenCalledWith("id-1"));
  });

  it("creates a server-wide invite with one click and shows its QR", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    librariesListMock.mockResolvedValue(apiOk([]));
    createMock.mockResolvedValue(
      apiOk(makeToken({ id: "id-srv", token: "tok-srv", scope_type: "server", library_id: null, item_id: null })),
    );

    renderShares();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.shares.invite }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({
        scope_type: "server",
        expires_in_seconds: 7 * 24 * 3600,
      }),
    );

    const dialog = await screen.findByRole("dialog", { name: strings.admin.shares.invite });
    expect(await within(dialog).findByRole("img", { name: strings.admin.shares.scanToJoin })).toBeInTheDocument();
    expect(within(dialog).getByText(`${window.location.origin}/share/tok-srv`)).toBeInTheDocument();
  });
});
