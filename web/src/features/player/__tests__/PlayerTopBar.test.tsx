import { describe, expect, it, vi } from "vitest";
import { render } from "@testing-library/react";
import { makePartySeat } from "@/test/factories";
import { PlayerTopBar } from "@/features/player/components/PlayerTopBar";

const baseProps = {
  title: "The Silent Void",
  episodeLabel: "",
  episodeName: "",
  chromeVisible: true,
  onBack: vi.fn(),
  onClose: vi.fn(),
};

describe("PlayerTopBar presence cluster", () => {
  it("renders each watching member's profile avatar, not initials", () => {
    const seats = [
      { ...makePartySeat("u-1", "Alice", true), avatar_key: "7" },
      { ...makePartySeat("u-2", "Bob", true), avatar_key: "3" },
    ];
    render(<PlayerTopBar {...baseProps} party={{ seats, playing: true }} />);
    expect(document.querySelector('img[src="/avatars/7.webp"]')).not.toBeNull();
    expect(document.querySelector('img[src="/avatars/3.webp"]')).not.toBeNull();
  });

  it("falls back to initials when a seat has no avatar", () => {
    const seats = [makePartySeat("u-1", "Alice", true)];
    render(<PlayerTopBar {...baseProps} party={{ seats, playing: false }} />);
    expect(document.querySelector("img")).toBeNull();
  });
});
