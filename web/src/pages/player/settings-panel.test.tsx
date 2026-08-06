import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { SettingsPanel } from "@/pages/player/settings-panel";
import { mockPlayer } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("SettingsPanel", () => {
  it("renders the settings drawer with quality, audio, and subtitle options", () => {
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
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
    expect(screen.getByRole("button", { name: strings.player.off })).toBeInTheDocument();
    expect(screen.getByText("1080p")).toBeInTheDocument();
  });
});
