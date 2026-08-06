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
import { AdminLibraryFormPage } from "@/pages/admin/AdminLibraryFormPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// Mirrors the app's route nesting (router.ts) so the page's
// `useSearch({ from: "/auth-guard/shell/admin/libraries/new" })` resolves.
function renderAdminLibraryForm() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const libraryFormRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/libraries/new",
    validateSearch: (search: Record<string, unknown>) => ({
      library: typeof search.library === "string" ? search.library : undefined,
    }),
    component: AdminLibraryFormPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([libraryFormRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/libraries/new"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AdminLibraryFormPage", () => {
  it("renders the add-library form with its title", async () => {
    renderAdminLibraryForm();

    expect(await screen.findByRole("heading", { name: strings.admin.libraries.add })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.libraries.save })).toBeInTheDocument();
  });
});
