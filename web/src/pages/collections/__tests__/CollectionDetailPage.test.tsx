import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { CollectionDetailPage } from "../CollectionDetailPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// Mirrors the app's route nesting (router.ts): auth-guard → shell → collections/$id,
// so the page's `useParams({ from: "/auth-guard/shell/collections/$id" })` resolves.
function renderCollectionDetailPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const collectionRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/collections/$id",
    component: CollectionDetailPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([collectionRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/collections/col-scifi"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("CollectionDetailPage", () => {
  it("renders the collection name with its item count", async () => {
    renderCollectionDetailPage();

    expect(await screen.findByRole("heading", { name: "Sci-Fi Favorites" })).toBeInTheDocument();
    expect(screen.getByText(strings.library.items(5))).toBeInTheDocument();
  });

  it("offers the edit-mode toggle", async () => {
    renderCollectionDetailPage();

    expect(await screen.findByText(strings.collections.editMode)).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: strings.collections.editMode })).toBeInTheDocument();
  });
});
