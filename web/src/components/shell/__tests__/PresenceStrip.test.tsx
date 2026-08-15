import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { PresenceStrip } from "@/components/shell/PresenceStrip";
import { mockPresence } from "@/lib/mock";

describe("PresenceStrip", () => {
  it("renders who is watching now", () => {
    render(<PresenceStrip entries={mockPresence} />);
    expect(screen.getByText("Watching now")).toBeInTheDocument();
    expect(screen.getByText("Alice")).toBeInTheDocument();
  });
});
