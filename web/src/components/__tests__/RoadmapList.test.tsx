import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import type { RoadmapRelease } from "@/lib/roadmap";

const { useRoadmapReleasesMock } = vi.hoisted(() => ({ useRoadmapReleasesMock: vi.fn() }));

vi.mock("@/hooks/use-meta", () => ({ useRoadmapReleases: useRoadmapReleasesMock }));

import { RoadmapList } from "@/components/RoadmapList";

const RELEASES: RoadmapRelease[] = [
  {
    version: "0.9",
    title: "What's new",
    releasedAt: 1788220800,
    changes: [{ id: "party-mode", text: "Party mode", kind: "added" }],
  },
  {
    version: "0.8",
    title: "Foundations",
    releasedAt: 1784073600,
    changes: [{ id: "hls-audio-fix", text: "HLS audio fix", kind: "fixed" }],
  },
];

describe("RoadmapList", () => {
  it("renders releases, flags the latest, and labels each change kind", () => {
    useRoadmapReleasesMock.mockReturnValue({
      data: RELEASES,
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    });

    renderWithProvider(<RoadmapList />);

    expect(screen.getByText("What's new")).toBeInTheDocument();
    expect(screen.getByText("Foundations")).toBeInTheDocument();
    expect(screen.getByText(strings.roadmap.latest)).toBeInTheDocument();
    expect(screen.getByText(strings.roadmap.kindLabels.added)).toBeInTheDocument();
    expect(screen.getByText(strings.roadmap.kindLabels.fixed)).toBeInTheDocument();
  });

  it("offers a retry when the feed fails", () => {
    useRoadmapReleasesMock.mockReturnValue({
      data: undefined,
      isLoading: false,
      isError: true,
      refetch: vi.fn(),
    });

    renderWithProvider(<RoadmapList />);

    expect(screen.getByText(strings.roadmap.loadError)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.roadmap.retry })).toBeInTheDocument();
  });

  it("shows an empty message when there are no releases", () => {
    useRoadmapReleasesMock.mockReturnValue({
      data: [],
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    });

    renderWithProvider(<RoadmapList />);

    expect(screen.getByText(strings.roadmap.empty)).toBeInTheDocument();
  });

  it("shows a placeholder while loading", () => {
    useRoadmapReleasesMock.mockReturnValue({
      data: undefined,
      isLoading: true,
      isError: false,
      refetch: vi.fn(),
    });

    const { container } = renderWithProvider(<RoadmapList />);

    expect(container.querySelector('[aria-hidden="true"]')).not.toBeNull();
    expect(screen.queryByText("What's new")).not.toBeInTheDocument();
  });
});
