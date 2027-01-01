import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { strings } from "@/lib/strings";

describe("LoadMoreButton", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("offers a refresh retry even on a terminal page without observing it", () => {
    const observe = vi.fn();
    vi.stubGlobal("IntersectionObserver", class { observe = observe; });
    const retry = vi.fn();
    render(<LoadMoreButton recovery="refresh" onLoadMore={retry} />);
    expect(observe).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it("loads once on visibility, disconnects, and requires manual recovery after failure", () => {
    let intersect = () => {};
    const disconnect = vi.fn();
    vi.stubGlobal("IntersectionObserver", class {
      constructor(notify: (entries: { isIntersecting: boolean }[]) => void) {
        intersect = () => notify([{ isIntersecting: true }]);
      }
      observe() {}
      disconnect = disconnect;
    });
    const load = vi.fn();
    const { rerender } = render(<LoadMoreButton onLoadMore={load} />);
    expect(screen.getByRole("button")).toHaveClass("sr-only", "focus:not-sr-only");
    intersect();
    intersect();
    expect(load).toHaveBeenCalledTimes(1);
    rerender(<LoadMoreButton recovery onLoadMore={load} />);
    expect(disconnect).toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent(strings.pagination.pageInterrupted);
    expect(screen.getByRole("button")).not.toHaveClass("sr-only");
    intersect();
    expect(load).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button"));
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("renders the load-more label", () => {
    render(<LoadMoreButton onLoadMore={() => {}} />);
    expect(screen.getByRole("button", { name: strings.pagination.loadMore })).toBeInTheDocument();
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
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(strings.common.loading);
    expect(status.querySelector(".animate-spin")).toHaveAttribute("aria-hidden", "true");
  });
});
