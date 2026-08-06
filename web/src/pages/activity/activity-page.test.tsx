import { describe, expect, it } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { ActivityPage } from "@/pages/activity/ActivityPage";
import { renderWithProvider } from "@/test/render-page";

describe("ActivityPage", () => {
  it("renders feed entries with relative times", () => {
    renderWithProvider(<ActivityPage />);

    expect(screen.getByText("Playback started: The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("Library scan complete")).toBeInTheDocument();
    expect(screen.getAllByText("Just now").length).toBeGreaterThan(0);
  });

  it("marks every entry read", () => {
    renderWithProvider(<ActivityPage />);

    expect(screen.getAllByLabelText("Unread").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: "Mark all read" }));

    expect(screen.queryAllByLabelText("Unread").length).toBe(0);
  });
});
