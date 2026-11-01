import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Pagination } from "@/components/ui/Pagination";
import { strings } from "@/lib/strings";

describe("Pagination", () => {
  it("renders nothing for a single page", () => {
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    const { container } = render(
      <Pagination page={1} totalPages={1} onPrevious={onPrevious} onNext={onNext} />,
    );
    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });

  it("shows the label, disables the ends, and reports navigation", () => {
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    render(
      <Pagination page={1} totalPages={3} onPrevious={onPrevious} onNext={onNext} />,
    );

    expect(screen.getByLabelText(strings.common.pagination.label)).toBeInTheDocument();
    expect(
      screen.getByText(strings.common.pagination.pageLabel(1, 3)),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: strings.common.pagination.previous }),
    ).toBeDisabled();
    expect(
      screen.getByRole("button", { name: strings.common.pagination.next }),
    ).not.toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: strings.common.pagination.next }));
    expect(onNext).toHaveBeenCalledTimes(1);
    expect(onPrevious).not.toHaveBeenCalled();
  });

  it("disables next on the last page", () => {
    render(
      <Pagination page={3} totalPages={3} onPrevious={vi.fn()} onNext={vi.fn()} />,
    );
    expect(
      screen.getByRole("button", { name: strings.common.pagination.next }),
    ).toBeDisabled();
    expect(
      screen.getByRole("button", { name: strings.common.pagination.previous }),
    ).not.toBeDisabled();
  });
});
