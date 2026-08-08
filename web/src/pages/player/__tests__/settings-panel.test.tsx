import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SettingsPanel } from "@/pages/player/settings-panel";
import { mockPlayer } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("SettingsPanel", () => {
  it("moves focus into the panel on open (useModalFocus)", () => {
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="quality"
        qualities={mockPlayer.qualities}
        activeQuality="q-1080"
        onQualityChange={vi.fn()}
        audioTracks={mockPlayer.audioTracks}
        activeAudio="au-1"
        onAudioChange={vi.fn()}
        subtitleTracks={mockPlayer.subtitleTracks}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
      />,
    );

    expect(document.activeElement).toBe(screen.getByRole("dialog"));
  });

  it("renders the quality tab by default with its options", () => {
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="quality"
        qualities={mockPlayer.qualities}
        activeQuality="q-1080"
        onQualityChange={vi.fn()}
        audioTracks={mockPlayer.audioTracks}
        activeAudio="au-1"
        onAudioChange={vi.fn()}
        subtitleTracks={mockPlayer.subtitleTracks}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: strings.player.settings })).toBeInTheDocument();
    // Quality is the active tab — its options are visible…
    expect(screen.getByText("1080p")).toBeInTheDocument();
    // …while the other tabs' options are not rendered yet.
    expect(screen.queryByRole("button", { name: strings.player.off })).not.toBeInTheDocument();
  });

  it("switches to the subtitles tab and shows its options", () => {
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="quality"
        qualities={mockPlayer.qualities}
        activeQuality="q-1080"
        onQualityChange={vi.fn()}
        audioTracks={mockPlayer.audioTracks}
        activeAudio="au-1"
        onAudioChange={vi.fn()}
        subtitleTracks={mockPlayer.subtitleTracks}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByRole("button", { name: strings.player.off })).toBeInTheDocument();
    expect(screen.queryByText("1080p")).not.toBeInTheDocument();
  });
});
