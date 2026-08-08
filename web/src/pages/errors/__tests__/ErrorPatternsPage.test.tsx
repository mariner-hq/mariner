import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { ErrorPatternsPage } from "../ErrorPatternsPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("ErrorPatternsPage", () => {
  it("renders the plain-language error patterns showcase with its title", () => {
    renderWithProvider(<ErrorPatternsPage />);
    expect(screen.getByRole("heading", { name: strings.errorPages.patterns.title })).toBeInTheDocument();
  });
});
