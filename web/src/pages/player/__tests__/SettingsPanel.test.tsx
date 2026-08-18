import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SettingsPanel, type SubtitleTrackOption } from "@/pages/player/SettingsPanel";
import { strings } from "@/lib/strings";

const qualities = [
  { id: "auto", label: strings.player.auto, bitrate: "", description: strings.player.recommended },
  { id: "0", label: "1080p", bitrate: "5.0 Mbps" },
  { id: "1", label: "720p", bitrate: "2.8 Mbps" },
];

const subtitles: SubtitleTrackOption[] = [
  { id: "sub-1", label: "en", language: "en", forced: false },
  { id: "sub-2", label: "fr", language: "fr", forced: true },
];

function renderPanel() {
  return render(
    <SettingsPanel
      open
      onClose={vi.fn()}
      initialTab="quality"
      qualities={qualities}
      activeQuality="0"
      onQualityChange={vi.fn()}
      mode="hls"
      audioTracks={[]}
      activeAudio={null}
      onAudioChange={vi.fn()}
      subtitleTracks={subtitles}
      activeSubtitle={null}
      onSubtitleChange={vi.fn()}
      subtitleOffset={0}
      onSubtitleOffsetChange={vi.fn()}
    />,
  );
}

describe("SettingsPanel", () => {
  it("moves focus into the panel on open (useModalFocus)", () => {
    renderPanel();

    expect(document.activeElement).toBe(screen.getByRole("dialog"));
  });

  it("renders the quality tab by default with its options", () => {
    renderPanel();

    expect(screen.getByRole("heading", { name: strings.player.settings })).toBeInTheDocument();
    expect(screen.getByText("1080p")).toBeInTheDocument();
    expect(screen.getByText("720p")).toBeInTheDocument();
    expect(screen.getByText(strings.player.transcodeReason)).toBeInTheDocument();
    // …while the other tabs' options are not rendered yet.
    expect(screen.queryByRole("button", { name: strings.player.off })).not.toBeInTheDocument();
  });

  it("shows an honest empty state on the audio tab", () => {
    renderPanel();

    fireEvent.click(screen.getByRole("tab", { name: strings.player.audio }));
    expect(screen.getByText(strings.player.noAudioTracks)).toBeInTheDocument();
  });

  it("describes direct play without exposing the mechanics and hides the ladder", () => {
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="quality"
        qualities={qualities}
        activeQuality="0"
        onQualityChange={vi.fn()}
        mode="direct"
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={[]}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
      />,
    );

    expect(screen.getByText(strings.player.directPlayNote)).toBeInTheDocument();
    expect(screen.queryByText("1080p")).not.toBeInTheDocument();
  });

  it("adjusts the manual subtitle sync offset", () => {
    const onSubtitleOffsetChange = vi.fn();
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="subtitles"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        mode="hls"
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle="sub-1"
        onSubtitleChange={vi.fn()}
        subtitleOffset={0.5}
        onSubtitleOffsetChange={onSubtitleOffsetChange}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleSyncForward }));
    expect(onSubtitleOffsetChange).toHaveBeenCalledWith(1);
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleSyncReset }));
    expect(onSubtitleOffsetChange).toHaveBeenCalledWith(0);
  });

  it("switches to the subtitles tab and shows its options with forced badges", () => {
    renderPanel();

    fireEvent.click(screen.getByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByRole("button", { name: strings.player.off })).toBeInTheDocument();
    expect(screen.getByText("en")).toBeInTheDocument();
    expect(screen.getByText("fr")).toBeInTheDocument();
    expect(screen.getByText(strings.player.forced)).toBeInTheDocument();
    expect(screen.queryByText("1080p")).not.toBeInTheDocument();
  });

  it("shows the no-subtitles empty state when the track list is empty", () => {
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="subtitles"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        mode="hls"
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={[]}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
      />,
    );

    expect(screen.getByText(strings.player.noSubtitles)).toBeInTheDocument();
  });
});
