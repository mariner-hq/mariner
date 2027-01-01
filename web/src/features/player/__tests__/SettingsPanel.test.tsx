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
    burnable: false,
    selectable: true,
    hearingImpaired: false,
  },
  {
    id: "sub-2",
    label: "French",
    languageName: "French",
    language: "fr",
    forced: true,
    servable: true,
    burnable: false,
    selectable: true,
    hearingImpaired: false,
  },
];

function renderPanel() {
  return render(
    <SettingsPanel
      open
      onClose={vi.fn()}
      initialTab="quality"
      quality={{ qualities, activeQuality: "0", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
      audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
      subtitles={{ subtitleTracks: subtitles, activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
      chapters={{ chapters: [], onSelect: vi.fn() }}
    />,
  );
}

describe("SettingsPanel", () => {
  it("reopens Quality after selecting Audio and closing", () => {
    const panel = (open: boolean) => (
      <SettingsPanel
        open={open}
        onClose={vi.fn()}
        initialTab="quality"
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: null, controllable: true }}
        audio={{ audioTracks: [{ id: "1", label: "English", channels: "2" }], activeAudio: "1", onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
      />
    );
    const { rerender } = render(panel(true));
    fireEvent.click(screen.getByRole("tab", { name: strings.player.audio }));
    expect(screen.getByText("English")).toBeVisible();
    rerender(panel(false));
    rerender(panel(true));
    expect(screen.getByRole("tab", { name: strings.player.quality })).toHaveAttribute("aria-selected", "true");
  });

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
    expect(screen.queryByRole("button", { name: strings.player.off })).not.toBeInTheDocument();
  });

  it("hides the audio tab when there are no alternate tracks, and shows it when there are", () => {
    renderPanel();

    // No alternate audio tracks today (the HLS ladder muxes one shared
    // stream) — the tab is hidden instead of a dead "nothing here" surface.
    expect(screen.queryByRole("tab", { name: strings.player.audio })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.player.subtitles })).toBeInTheDocument();

    const { unmount } = renderPanel();
    unmount();
    render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="audio"
        quality={{ qualities, activeQuality: "0", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [{ id: "aac", label: "AAC 2.0", channels: "2.0" }], activeAudio: "aac", onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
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
        quality={{ qualities, activeQuality: "0", onQualityChange: vi.fn(), explanation: { mode: "direct", reason: "direct_supported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: [], activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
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
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: "sub-1", onSubtitleChange: vi.fn(), subtitleOffset: 0.5, onSubtitleOffsetChange, subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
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
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: [], activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
      />,
    );

    expect(screen.getByText(strings.player.noSubtitles)).toBeInTheDocument();
    expect(screen.queryByText(strings.player.subtitleSync)).not.toBeInTheDocument();
    expect(screen.queryByText(strings.player.subtitleStyle)).not.toBeInTheDocument();
  });

  it("reopens on the requested tab even after a previous open (CC button case)", () => {
    const { rerender } = render(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="quality"
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
      />,
    );
    rerender(
      <SettingsPanel
        open={false}
        onClose={vi.fn()}
        initialTab="quality"
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
      />,
    );
    rerender(
      <SettingsPanel
        open
        onClose={vi.fn()}
        initialTab="subtitles"
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: null, onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange: vi.fn() }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
      />,
    );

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
        quality={{ qualities, activeQuality: "auto", onQualityChange: vi.fn(), explanation: { mode: "hls", reason: "codec_unsupported" }, controllable: true }}
        audio={{ audioTracks: [], activeAudio: null, onAudioChange: vi.fn() }}
        subtitles={{ subtitleTracks: subtitles, activeSubtitle: "sub-1", onSubtitleChange: vi.fn(), subtitleOffset: 0, onSubtitleOffsetChange: vi.fn(), subtitleStyle: DEFAULT_SUBTITLE_STYLE, onSubtitleStyleChange }}
        chapters={{ chapters: [], onSelect: vi.fn() }}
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
