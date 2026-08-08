import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { LanguagePage } from "../LanguagePage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("LanguagePage", () => {
  it("renders the interface-language showcase with its title", () => {
    renderWithProvider(<LanguagePage />);
    expect(screen.getByRole("heading", { name: strings.errorPages.language })).toBeInTheDocument();
  });
});
