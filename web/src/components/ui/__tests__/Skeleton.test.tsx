import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { Skeleton } from "@/components/ui/Skeleton";

describe("Skeleton", () => {
  it("renders a shimmer placeholder", () => {
    const { container } = render(<Skeleton className="h-10 w-10" />);
    expect(container.querySelector(".animate-pulse")).toBeInTheDocument();
  });
});
