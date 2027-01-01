import { describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import type { Release } from "@/lib/changelog";

const { useChangelogMock } = vi.hoisted(() => ({ useChangelogMock: vi.fn() }));

vi.mock("@/hooks/use-meta", () => ({ useChangelog: useChangelogMock }));

import { ChangelogFeed } from "@/pages/meta/ChangelogPage";

const RELEASES: Release[] = [
  {
    version: "0.9.0",
    sections: [{ heading: "Added", paragraphs: [], bullets: ["Party mode"] }],
  },
  {
    version: "0.8.0",
    date: "2026-12-03",
    sections: [{ heading: "Fixed", paragraphs: [], bullets: ["HLS audio fix"] }],
  },
];

describe("ChangelogList", () => {
  it("renders releases, flags the latest, and labels each change kind", () => {
    useChangelogMock.mockReturnValue({
      data: RELEASES,
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    });

    renderWithProvider(<ChangelogFeed />);

    expect(screen.getByText("Party mode")).toBeVisible();
    expect(screen.getByText("HLS audio fix")).not.toBeVisible();
    fireEvent.click(screen.getByText(strings.changelog.version("0.8.0")));
    expect(screen.getByText("HLS audio fix")).toBeVisible();
    expect(screen.getByText(/December 3, 2026/)).toHaveAttribute("datetime", "2026-12-03");
    expect(screen.getByText(strings.changelog.latest)).toBeInTheDocument();
    expect(screen.getByText(strings.changelog.categories.Added)).toBeInTheDocument();
    expect(screen.getByText(strings.changelog.categories.Fixed)).toBeInTheDocument();
  });

  it("offers a retry when the feed fails", () => {
    const refetch = vi.fn();
    useChangelogMock.mockReturnValue({
      data: undefined,
      isLoading: false,
      isError: true,
      refetch,
    });

    renderWithProvider(<ChangelogFeed />);

    expect(screen.getByText(strings.changelog.loadError)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.changelog.retry }));
    expect(refetch).toHaveBeenCalledOnce();
  });

  it("shows an empty message when there are no releases", () => {
    useChangelogMock.mockReturnValue({
      data: [],
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    });

    renderWithProvider(<ChangelogFeed />);

    expect(screen.getByText(strings.changelog.empty)).toBeInTheDocument();
  });

  it("shows a placeholder while loading", () => {
    useChangelogMock.mockReturnValue({
      data: undefined,
      isLoading: true,
      isError: false,
      refetch: vi.fn(),
    });

    const { container } = renderWithProvider(<ChangelogFeed />);

    expect(container.querySelector('[aria-hidden="true"]')).not.toBeNull();
    expect(screen.queryByText(strings.changelog.latest)).not.toBeInTheDocument();
  });
});
