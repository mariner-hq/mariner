import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SettingsPanel, type SubtitleTrackOption } from "@/features/player/components/SettingsPanel";
import { DEFAULT_SUBTITLE_STYLE } from "@/features/player/hooks/use-player";
import { strings } from "@/lib/strings";

const qualities = [
  { id: "auto", label: strings.player.auto, bitrate: "", description: strings.player.recommended },
  { id: "0", label: "1080p", bitrate: "5.0 Mbps" },
  { id: "1", label: "720p", bitrate: "2.8 Mbps" },
];

const subtitles: SubtitleTrackOption[] = [
  {
    id: "sub-1",
    label: "English",
    languageName: "English",
    language: "en",
    forced: false,
    servable: true,
    hearingImpaired: false,
  },
  {
    id: "sub-2",
    label: "French",
    languageName: "French",
    language: "fr",
    forced: true,
    servable: true,
    hearingImpaired: false,
  },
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
      qualityControllable
      explanation={{ mode: "hls", reason: "codec_unsupported" }}
      audioTracks={[]}
      activeAudio={null}
      onAudioChange={vi.fn()}
      subtitleTracks={subtitles}
      activeSubtitle={null}
      onSubtitleChange={vi.fn()}
      subtitleOffset={0}
      onSubtitleOffsetChange={vi.fn()}
      subtitleStyle={DEFAULT_SUBTITLE_STYLE}
      onSubtitleStyleChange={vi.fn()}
      chapters={[]}
      onChapterSelect={vi.fn()}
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

  it("hides the audio tab when there are no alternate tracks, and shows it when there are", () => {
    renderPanel();

    // No alternate audio tracks today (the HLS ladder muxes one shared
    // stream) — the tab is hidden instead of a dead "nothing here" surface.
    expect(screen.queryByRole("tab", { name: strings.player.audio })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.player.subtitles })).toBeInTheDocument();

    // With tracks present the tab returns and shows the empty-state only for
    // the case it describes.
    const { unmount } = renderPanel();
    unmount();
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="audio"
        qualities={qualities}
        activeQuality="0"
        onQualityChange={vi.fn()}
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[{ id: "aac", label: "AAC 2.0", channels: "2.0" }]}
        activeAudio="aac"
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );
    expect(screen.getByRole("tab", { name: strings.player.audio })).toBeInTheDocument();
    expect(screen.getByText("AAC 2.0")).toBeInTheDocument();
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
        qualityControllable
        explanation={{ mode: "direct", reason: "direct_supported" }}
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={[]}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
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
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle="sub-1"
        onSubtitleChange={vi.fn()}
        subtitleOffset={0.5}
        onSubtitleOffsetChange={onSubtitleOffsetChange}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );

    // The "+" button increases the offset, which shifts cues EARLIER.
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleSyncEarlier }));
    expect(onSubtitleOffsetChange).toHaveBeenCalledWith(1);
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleSyncReset }));
    expect(onSubtitleOffsetChange).toHaveBeenCalledWith(0);
    // The "−" button decreases the offset (starting from 0.5), which shifts
    // cues LATER.
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleSyncLater }));
    expect(onSubtitleOffsetChange).toHaveBeenCalledWith(0);
  });

  it("switches to the subtitles tab and shows its options with forced badges", () => {
    renderPanel();

    fireEvent.click(screen.getByRole("tab", { name: strings.player.subtitles }));
    expect(screen.getByRole("button", { name: strings.player.off })).toBeInTheDocument();
    expect(screen.getByText("English")).toBeInTheDocument();
    expect(screen.getByText("French")).toBeInTheDocument();
    // The raw ISO code is the secondary line.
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
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={[]}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );

    expect(screen.getByText(strings.player.noSubtitles)).toBeInTheDocument();
    // No tracks → the sync + style controls are pointless and hidden.
    expect(screen.queryByText(strings.player.subtitleSync)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.player.subtitleStyle)).not.toBeInTheDocument();
  });

  it("reopens on the requested tab even after a previous open (CC button case)", () => {
    const { rerender } = render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="quality"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );
    // The drawer renders null while closed but stays mounted — local tab state
    // survives, so the next open must re-sync to its requested tab.
    rerender(
      <SettingsPanel
        open={false}
        onClose={vi.fn()}
        initialTab="quality"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );
    rerender(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="subtitles"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );

    // The subtitles tab is active — not the previously shown quality tab.
    expect(screen.getByRole("button", { name: strings.player.off })).toBeInTheDocument();
    expect(screen.queryByText("1080p")).not.toBeInTheDocument();
  });

  it("adjusts the subtitle appearance through the style controls", () => {
    const onSubtitleStyleChange = vi.fn();
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="subtitles"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
      qualityControllable
        audioTracks={[]}
        activeAudio={null}
        onAudioChange={vi.fn()}
        subtitleTracks={subtitles}
        activeSubtitle="sub-1"
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={onSubtitleStyleChange}
        chapters={[]}
        onChapterSelect={vi.fn()}
      />,
    );

    expect(screen.getByText(strings.player.subtitleStyle)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleSizeLarge }));
    expect(onSubtitleStyleChange).toHaveBeenCalledWith({ ...DEFAULT_SUBTITLE_STYLE, size: "lg" });
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleColorYellow }));
    expect(onSubtitleStyleChange).toHaveBeenCalledWith({ ...DEFAULT_SUBTITLE_STYLE, color: "yellow" });
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleBackgroundNone }));
    expect(onSubtitleStyleChange).toHaveBeenCalledWith({ ...DEFAULT_SUBTITLE_STYLE, background: "none" });
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitlePositionHigh }));
    expect(onSubtitleStyleChange).toHaveBeenCalledWith({ ...DEFAULT_SUBTITLE_STYLE, position: "high" });
  });
});
