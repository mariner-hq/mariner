import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { OfflinePage } from "../OfflinePage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("OfflinePage", () => {
  it("renders the offline state with its title", () => {
    renderWithProvider(<OfflinePage />);
    expect(screen.getByRole("heading", { name: strings.errorPages.offlineTitle })).toBeInTheDocument();
  });
});
