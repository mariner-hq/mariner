import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { createNavigateMock } from "@/test/mocks/router";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const navigate = createNavigateMock();

// The page only reads search state + navigates — no route tree needed.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return {
    ...actual,
    useNavigate: () => navigate,
    useSearch: () => ({ sort: "name_asc", view: "grid" }),
  };
});

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { CollectionsPage } from "@/pages/collections/CollectionsPage";

const mocks = createClientMocks(clientRef.current!);
const listGetMock = mocks("collections.list.get");
const listPostMock = mocks("collections.list.post");
const smartListGetMock = mocks("smart_playlists.list.get");

const COLLECTIONS = [
  { id: "col-1", name: "Sci-Fi Favorites", item_count: 5, created_at: 1, updated_at: 1 },
  { id: "col-2", name: "Neo-noir Nights", item_count: 2, created_at: 2, updated_at: 2 },
];
const PLAYLISTS = [{ id: "pl-1", name: "Weekend Sci-Fi", rules: null, sorts: null, created_at: 1, updated_at: 1 }];

beforeEach(() => {
  navigate.mockReset();
  listGetMock.mockReset();
  listPostMock.mockReset();
  smartListGetMock.mockReset();
  listGetMock.mockResolvedValue(apiOk(COLLECTIONS));
  smartListGetMock.mockResolvedValue(apiOk(PLAYLISTS));
});

describe("CollectionsPage", () => {
  it("renders the collection cards with real counts", async () => {
    renderWithProvider(<CollectionsPage />);

    expect(await screen.findByText("Sci-Fi Favorites")).toBeInTheDocument();
    expect(screen.getByText(strings.collections.items(5))).toBeInTheDocument();
    expect(screen.getByText("Neo-noir Nights")).toBeInTheDocument();
    expect(screen.getByText(strings.collections.items(2))).toBeInTheDocument();
  });

  it("renders smart playlists with the smart badge", async () => {
    renderWithProvider(<CollectionsPage />);

    expect(await screen.findByText("Weekend Sci-Fi")).toBeInTheDocument();
    expect(screen.getByText(strings.collections.smart)).toBeInTheDocument();
  });

  it("offers new-collection and new-smart-playlist entry points", async () => {
    renderWithProvider(<CollectionsPage />);

    expect(await screen.findByRole("button", { name: strings.collections.createCollection })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.collections.newPlaylist }));

    expect(navigate).toHaveBeenCalledWith({ to: "/collections/new" });
  });

  it("shows the empty state when there are no collections or playlists", async () => {
    listGetMock.mockResolvedValue(apiOk([]));
    smartListGetMock.mockResolvedValue(apiOk([]));

    renderWithProvider(<CollectionsPage />);

    expect(await screen.findByText(strings.collections.emptyTitle)).toBeInTheDocument();
  });

  it("creates a collection from the dialog and navigates to it", async () => {
    listPostMock.mockResolvedValue(apiOk({ id: "col-new", name: "Weekend Sci-Fi", item_count: 0, created_at: 1, updated_at: 1 }));
    renderWithProvider(<CollectionsPage />);

    fireEvent.click(await screen.findByRole("button", { name: strings.collections.createCollection }));
    fireEvent.change(await screen.findByLabelText(strings.collections.nameLabel), { target: { value: "Weekend Sci-Fi" } });
    fireEvent.click(screen.getByRole("button", { name: strings.collections.createCollectionAction }));

    await waitFor(() => expect(listPostMock).toHaveBeenCalledWith({ name: "Weekend Sci-Fi" }));
    expect(navigate).toHaveBeenCalledWith(
      expect.objectContaining({ to: "/collections/$id", params: { id: "col-new" } }),
    );
  });
});
