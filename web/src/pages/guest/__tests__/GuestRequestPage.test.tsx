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
import { GuestRequestPage } from "../GuestRequestPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// Mirrors the app's guest nesting (router.ts): root → share/$token/request.
function renderGuestRequestPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const requestRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/share/$token/request",
    component: GuestRequestPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([requestRoute]),
    history: createMemoryHistory({ initialEntries: ["/share/tok-123/request"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("GuestRequestPage", () => {
  it("renders the guest request flow with its barcode prompt", async () => {
    renderGuestRequestPage();

    // The initial step asks for a barcode scan; the "request" copy lives on
    // the title field button (strings.guest.requestTitleField).
    expect(await screen.findByRole("heading", { name: strings.guest.barcodeTitle })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.guest.requestTitleField })).toBeInTheDocument();
  });
});
