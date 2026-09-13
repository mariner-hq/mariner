import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Badge } from "@/components/ui/Badge";

describe("Badge", () => {
  it("renders its label", () => {
    render(<Badge>Active</Badge>);
    expect(screen.getByText("Active")).toBeInTheDocument();
  });

  it("renders a decorative leading dot only when asked", () => {
    const { container, unmount } = render(
      <Badge variant="warning" dot>
        Away
      </Badge>,
    );
    expect(screen.getByText("Away")).toBeInTheDocument();
    expect(container.querySelector("span[aria-hidden='true']")).not.toBeNull();

    unmount();
    const plain = render(<Badge variant="warning">Away</Badge>);
    expect(plain.container.querySelector("span[aria-hidden='true']")).toBeNull();
  });
});
