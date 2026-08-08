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
import { ItemDetailPage } from "../ItemDetailPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// Mirrors the app's route nesting (router.ts): auth-guard → shell → item/$id,
// so the page's `useParams({ from: "/auth-guard/shell/item/$id" })` resolves.
function renderItemDetailPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const itemRoute = createRoute({ getParentRoute: () => shellRoute, path: "/item/$id", component: ItemDetailPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([itemRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/item/item-example_title"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("ItemDetailPage", () => {
  it("renders the item title and overview section", async () => {
    renderItemDetailPage();

    expect(await screen.findByRole("heading", { name: "Example Title" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.detail.overview })).toBeInTheDocument();
  });
});
