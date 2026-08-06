import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { ActivityList } from "@/components/activity/activity-list";
import { mockActivity } from "@/lib/mock";

describe("ActivityList", () => {
  it("renders entries with relative times", () => {
    render(<ActivityList entries={mockActivity} />);
    expect(screen.getByText("Playback started: The Silent Void")).toBeInTheDocument();
    expect(screen.getAllByText("Just now").length).toBeGreaterThan(0);
  });
});
