import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { SmartPlaylistBuilderPage } from "../SmartPlaylistBuilderPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("SmartPlaylistBuilderPage", () => {
  it("renders the smart playlist builder with its title", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);
    expect(screen.getByRole("heading", { name: strings.collections.newPlaylistTitle })).toBeInTheDocument();
  });
});
