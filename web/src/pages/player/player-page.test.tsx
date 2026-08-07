import { describe, expect, it } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { PlayerPage } from "@/pages/player/PlayerPage";
import { renderWithProvider } from "@/test/render-page";

// Mirrors the app's route nesting (router.ts): auth-guard → player.
function renderPlayerPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const playerRoute = createRoute({
    getParentRoute: () => authGuardRoute,
    path: "/player/$id",
    component: PlayerPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([playerRoute])]),
    history: createMemoryHistory({ initialEntries: ["/player/item-example_title-s3e4"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("PlayerPage", () => {
  it("renders the episode title and the resume prompt", async () => {
    renderPlayerPage();

    // The episode title appears twice: the top bar h1 and the recap overlay h2.
    expect((await screen.findAllByText("Example Title • S3:E4 Reload")).length).toBeGreaterThan(0);
    expect(await screen.findByText("Resume Playback")).toBeInTheDocument();
    expect(screen.getByText("Welcome back")).toBeInTheDocument();
  });

  it("resumes playback from the saved position and hides the prompt", async () => {
    renderPlayerPage();

    fireEvent.click(await screen.findByRole("button", { name: "Resume from 12:34" }));

    expect(screen.queryByText("Resume Playback")).not.toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Seek" })).toHaveAttribute("aria-valuenow", "754");
  });

  it("exposes the seek bar and transport controls", async () => {
    renderPlayerPage();

    expect(await screen.findByRole("slider", { name: "Seek" })).toBeInTheDocument();
    // Central play overlay + bottom-bar toggle both read "Play" while paused.
    expect(screen.getAllByRole("button", { name: "Play" }).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Settings" })).toBeInTheDocument();
  });
});
