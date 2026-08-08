import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { DownloadsPage } from "../DownloadsPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("DownloadsPage", () => {
  it("renders the downloads manager with its title", () => {
    renderWithProvider(<DownloadsPage />);
    expect(screen.getByRole("heading", { name: strings.downloads.title })).toBeInTheDocument();
  });
});
