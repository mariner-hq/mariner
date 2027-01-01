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
import { AboutPage } from "../AboutPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

// The page renders a `Link` (back), which needs router context.
function renderAboutPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const aboutRoute = createRoute({ getParentRoute: () => rootRoute, path: "/about", component: AboutPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([aboutRoute]),
    history: createMemoryHistory({ initialEntries: ["/about"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("AboutPage", () => {
  it("links to release history and both ways to support Mariner", async () => {
    renderAboutPage();
    expect(await screen.findByRole("link", { name: strings.changelog.title })).toHaveAttribute("href", "/changelog");
    expect(screen.getByRole("link", { name: strings.support.title })).toHaveAttribute("href", "/donate");
    expect(screen.getByText(strings.support.star)).toBeVisible();
    expect(screen.getByText(strings.support.sponsor)).toBeVisible();
  });

  it("renders the exact TMDb notice required by the API terms", async () => {
    renderAboutPage();

    expect(
      await screen.findByText(
        "This application uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.",
      ),
    ).toBeInTheDocument();
  });

  it("leads with the Mariner brand lockup", async () => {
    renderAboutPage();

    expect(
      await screen.findByRole("heading", { level: 2, name: strings.brand.wordmark }),
    ).toBeInTheDocument();
    expect(screen.getByText(strings.brand.wordmarkTagline)).toBeInTheDocument();
  });

  it("shows the approved TMDb logo unmodified", async () => {
    renderAboutPage();

    const logo = await screen.findByRole("img", { name: strings.about.tmdb.logoAlt });
    expect(logo).toHaveAttribute("src", "/providers/tmdb.svg");
  });

  it("shows a logo for every source that provides one", async () => {
    renderAboutPage();
    await screen.findByRole("img", { name: strings.about.tmdb.logoAlt });

    for (const alt of [
      strings.about.tvdb.logoAlt,
      strings.about.tvmaze.logoAlt,
      strings.about.subdl.logoAlt,
      strings.about.musicbrainz.logoAlt,
      strings.about.wikipedia.logoAlt,
    ]) {
      expect(screen.getByRole("img", { name: alt })).toBeInTheDocument();
    }
  });

  it("links both CC BY-SA notices to the license", async () => {
    renderAboutPage();
    await screen.findByText(strings.about.tvmaze.notice);

    const licenses = screen.getAllByRole("link", { name: strings.about.licenseLabel });
    expect(licenses).toHaveLength(2);
    for (const license of licenses) {
      expect(license).toHaveAttribute(
        "href",
        "https://creativecommons.org/licenses/by-sa/4.0/",
      );
    }
  });

  it("links directly to TheTVDB and TVmaze", async () => {
    renderAboutPage();

    expect(await screen.findByRole("link", { name: strings.about.tvdb.linkLabel })).toHaveAttribute(
      "href",
      "https://thetvdb.com",
    );
    expect(screen.getByRole("link", { name: strings.about.tvmaze.linkLabel })).toHaveAttribute(
      "href",
      "https://www.tvmaze.com",
    );
  });

  it("shows the subtitle provider credit at the point of attribution", async () => {
    renderAboutPage();

    expect(await screen.findByText(strings.about.opensubtitles.creditPrefix)).toBeInTheDocument();
    const credits = screen.getAllByRole("link", {
      name: strings.about.opensubtitles.linkLabel,
    });
    expect(credits.length).toBeGreaterThan(0);
    for (const credit of credits) {
      expect(credit).toHaveAttribute("href", strings.about.opensubtitles.link);
    }
    expect(screen.getByRole("img", { name: strings.about.subdl.logoAlt })).toBeInTheDocument();
  });
});
