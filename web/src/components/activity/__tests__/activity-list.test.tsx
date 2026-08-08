import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { ActivityList } from "@/components/activity/activity-list";
import { mockActivity } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("ActivityList", () => {
  it("renders entries with relative times", () => {
    render(<ActivityList entries={mockActivity} />);
    expect(screen.getByText("Playback started: The Silent Void")).toBeInTheDocument();
    expect(screen.getAllByText("Just now").length).toBeGreaterThan(0);
  });

  it("exposes the unread state to assistive tech — not color-only (ADR-049)", () => {
    render(<ActivityList entries={mockActivity} />);
    // The unread dot is role="img" + aria-label, so a screen reader hears it.
    expect(screen.getAllByRole("img", { name: strings.activity.unread }).length).toBeGreaterThan(0);
  });
});
