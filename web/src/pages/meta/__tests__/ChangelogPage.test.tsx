import { createMemoryHistory, createRouter, RouterProvider } from "@tanstack/react-router";
import { screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { strings } from "@/lib/strings";
import { rootRoute } from "@/routes/layout.routes";
import { changelogRoute, roadmapRoute } from "@/routes/meta.routes";
import { renderWithProvider } from "@/test/render-page";

it("redirects old bookmarks to the local release history", async () => {
  const router = createRouter({
    routeTree: rootRoute.addChildren([roadmapRoute, changelogRoute]),
    history: createMemoryHistory({ initialEntries: ["/roadmap"] }),
  });
  renderWithProvider(<RouterProvider router={router} />);
  expect(await screen.findByRole("heading", { name: strings.changelog.title })).toBeVisible();
  expect(router.state.location.pathname).toBe("/changelog");
  expect(await screen.findByText(strings.changelog.latest)).toBeVisible();
  expect(screen.getByText(strings.changelog.body)).toBeVisible();
  expect(screen.queryByText(/Unreleased/i)).not.toBeInTheDocument();
});
