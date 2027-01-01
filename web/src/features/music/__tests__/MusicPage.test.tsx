import { createMemoryHistory, createRootRoute, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, fireEvent, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { MusicPage } from "@/features/music/MusicPage";
import { listingContext } from "@/hooks/use-listing-visit";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";

const { artists } = vi.hoisted(() => ({ artists: vi.fn() }));
vi.mock("@/lib/client", () => ({ client: { music: { artists: { page: { get: artists } } } } }));
vi.mock("@/hooks/use-items", () => ({ useHomeFeed: () => ({}) }));

it("starts a fresh music visit at page one and restores the previous visit on Back", async () => {
  artists.mockImplementation(({ offset }: { offset: number }) => Promise.resolve(apiOk({
    items: [{ id: String(offset), name: `Artist ${offset}` }], offset, limit: 1, has_more: offset === 0,
  })));
  const root = createRootRoute({ beforeLoad: listingContext });
  const music = createRoute({ getParentRoute: () => root, path: "/music", component: MusicPage });
  const away = createRoute({ getParentRoute: () => root, path: "/away", component: () => <p>Away</p> });
  const history = createMemoryHistory({ initialEntries: ["/music"] });
  const router = createRouter({ routeTree: root.addChildren([music, away]), history });
  renderWithProvider(<RouterProvider router={router} />);
  fireEvent.click(await screen.findByText(strings.pagination.loadMore));
  await screen.findByText("Artist 1");
  act(() => history.push("/away"));
  await screen.findByText("Away");
  act(() => history.push("/music"));
  await screen.findByText("Artist 0");
  expect(screen.queryByText("Artist 1")).toBeNull();
  act(() => history.back());
  await screen.findByText("Away");
  act(() => history.back());
  await screen.findByText("Artist 1");
  expect(artists).toHaveBeenCalledTimes(3);
});
