import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SettingsChaptersSection } from "@/features/player/components/SettingsChaptersSection";
import type { Chapter } from "@/features/player/lib/chapters";
import { strings } from "@/lib/strings";

const { usePlayerPositionMock } = vi.hoisted(() => ({
  usePlayerPositionMock: vi.fn(),
}));
vi.mock("@/features/player/hooks/use-player", () => ({
  usePlayerPosition: usePlayerPositionMock,
}));

const chapters: Chapter[] = [
  { id: "c1", startSeconds: 0, endSeconds: 90, title: "Opening" },
  { id: "c2", startSeconds: 90, endSeconds: null, title: null },
];

function position(at: number) {
  return { position: at, duration: 100, buffered: 100, sessionStart: 0, seekingDisabled: false };
}

describe("SettingsChaptersSection", () => {
  afterEach(() => usePlayerPositionMock.mockReset());

  it("lists chapters with their title or a numbered fallback and their start time", () => {
    usePlayerPositionMock.mockReturnValue(position(0));
    render(<SettingsChaptersSection chapters={chapters} onSelect={vi.fn()} />);

    expect(screen.getByText("Opening")).toBeInTheDocument();
    expect(screen.getByText(strings.player.chapterNumber(2))).toBeInTheDocument();
    expect(screen.getByText("01:30")).toBeInTheDocument();
  });

  it("highlights the chapter containing the playhead", () => {
    usePlayerPositionMock.mockReturnValue(position(120));
    render(<SettingsChaptersSection chapters={chapters} onSelect={vi.fn()} />);

    const second = screen.getByRole("button", { name: new RegExp(strings.player.chapterNumber(2)) });
    expect(second).toHaveAttribute("aria-current", "true");
  });

  it("jumps to a chapter's start time when clicked", () => {
    usePlayerPositionMock.mockReturnValue(position(0));
    const onSelect = vi.fn();
    render(<SettingsChaptersSection chapters={chapters} onSelect={onSelect} />);

    fireEvent.click(screen.getByRole("button", { name: /Opening/ }));
    expect(onSelect).toHaveBeenCalledWith(0);

    fireEvent.click(screen.getByRole("button", { name: new RegExp(strings.player.chapterNumber(2)) }));
    expect(onSelect).toHaveBeenCalledWith(90);
  });
});
