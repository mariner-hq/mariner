import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Banner } from "@/components/ui/banner";

describe("Banner", () => {
  it("renders its message with the offline variant", () => {
    render(<Banner variant="offline">You're offline</Banner>);
    expect(screen.getByRole("status")).toHaveTextContent("You're offline");
  });

  it("renders its message with the neutral variant", () => {
    render(<Banner variant="neutral">Session expired</Banner>);
    expect(screen.getByRole("status")).toHaveTextContent("Session expired");
  });
});
