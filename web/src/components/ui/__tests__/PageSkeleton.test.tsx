import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { PageSkeleton } from "@/components/ui/PageSkeleton";

function skeletonCount(container: HTMLElement): number {
  return container.querySelectorAll(".animate-pulse").length;
}

describe("PageSkeleton", () => {
  it("announces a loading status with generic content blocks by default", () => {
    const { container } = render(<PageSkeleton />);
    expect(screen.getByRole("status")).toBeInTheDocument();
    expect(skeletonCount(container)).toBeGreaterThan(0);
  });

  it("renders the title block only when requested", () => {
    const { container } = render(<PageSkeleton showTitle />);
    expect(skeletonCount(container)).toBe(6); // 2 title lines + 4 content blocks
  });

  it("renders shape-specific skeletons", () => {
    const { container: table } = render(<PageSkeleton shape="table" />);
    expect(skeletonCount(table)).toBe(6); // header + 5 rows

    const { container: dashboard } = render(<PageSkeleton shape="dashboard" />);
    expect(skeletonCount(dashboard)).toBe(10); // 8 tiles + 2 cards
  });
});
