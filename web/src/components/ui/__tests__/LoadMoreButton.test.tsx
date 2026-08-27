import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { strings } from "@/lib/strings";

describe("LoadMoreButton", () => {
  it("renders the load-more label", () => {
    render(<LoadMoreButton onLoadMore={() => {}} />);
    expect(screen.getByRole("button", { name: strings.library.loadMore })).toBeInTheDocument();
  });

  it("calls onLoadMore on click", () => {
    const onLoadMore = vi.fn();
    render(<LoadMoreButton onLoadMore={onLoadMore} />);
    fireEvent.click(screen.getByRole("button"));
    expect(onLoadMore).toHaveBeenCalledTimes(1);
  });

  it("is enabled without a spinner while idle", () => {
    render(<LoadMoreButton onLoadMore={() => {}} />);
    const button = screen.getByRole("button");
    expect(button).not.toBeDisabled();
    expect(button.querySelector(".animate-spin")).not.toBeInTheDocument();
  });

  it("is disabled with a spinner while loading", () => {
    render(<LoadMoreButton loading onLoadMore={() => {}} />);
    const button = screen.getByRole("button");
    expect(button).toBeDisabled();
    // The spinner is decorative — hidden from assistive tech.
    expect(button.querySelector(".animate-spin")).toHaveAttribute("aria-hidden", "true");
  });
});
