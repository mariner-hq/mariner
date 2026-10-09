import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { RoadmapPage } from "../RoadmapPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("RoadmapPage", () => {
  it("renders the roadmap and changelog with its title", () => {
    renderWithProvider(<RoadmapPage />);
    expect(screen.getByRole("heading", { name: strings.roadmap.title })).toBeInTheDocument();
  });

  it("renders the releases once the feed resolves", async () => {
    renderWithProvider(<RoadmapPage />);
    expect(await screen.findByText("What's new")).toBeInTheDocument();
    expect(screen.getByText(strings.roadmap.latest)).toBeInTheDocument();
  });
});
