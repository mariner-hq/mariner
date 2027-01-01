import { createMemoryHistory, createRootRoute, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, fireEvent, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ArtistPage } from "@/features/music/ArtistPage";
import { listingContext } from "@/hooks/use-listing-visit";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";

const { detail } = vi.hoisted(() => ({ detail: vi.fn() }));
vi.mock("@/lib/client", () => ({ client: { music: { artists: { getById: { get: detail } } } } }));

it("starts a fresh music visit at page one and restores the previous visit on Back", async () => {
  detail.mockImplementation((_id, { offset }: { offset: number }) => Promise.resolve(apiOk({
    artist: { name: "Artist", album_count: 2 },
    albums: [{ id: String(offset), title: `Album ${offset}` }], offset, limit: 1,
  })));
  const root = createRootRoute({ beforeLoad: listingContext });
  const auth = createRoute({ getParentRoute: () => root, id: "auth-guard" });
  const shell = createRoute({ getParentRoute: () => auth, id: "shell" });
  const music = createRoute({ getParentRoute: () => shell, path: "/artist/$id", component: ArtistPage });
  const away = createRoute({ getParentRoute: () => root, path: "/away", component: () => <p>Away</p> });
  const history = createMemoryHistory({ initialEntries: ["/artist/one"] });
  const router = createRouter({ routeTree: root.addChildren([auth.addChildren([shell.addChildren([music])]), away]), history });
  renderWithProvider(<RouterProvider router={router} />);
  fireEvent.click(await screen.findByText(strings.pagination.loadMore));
  await screen.findByText("Album 1");
  act(() => history.push("/away"));
  await screen.findByText("Away");
  act(() => history.push("/artist/one"));
  await screen.findByText("Album 0");
  expect(screen.queryByText("Album 1")).toBeNull();
  act(() => history.back());
  await screen.findByText("Away");
  act(() => history.back());
  await screen.findByText("Album 1");
  expect(detail).toHaveBeenCalledTimes(3);
});
