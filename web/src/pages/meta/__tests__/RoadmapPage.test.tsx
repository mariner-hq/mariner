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
});
