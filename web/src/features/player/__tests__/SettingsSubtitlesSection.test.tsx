import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

import { SettingsSubtitlesSection } from "@/features/player/components/SettingsSubtitlesSection";
import { DEFAULT_SUBTITLE_STYLE } from "@/features/player/hooks/use-player";
import type { SubtitleTrackOption } from "@/features/player/lib/settings-options";
import { strings } from "@/lib/strings";

function option(overrides: Partial<SubtitleTrackOption> = {}): SubtitleTrackOption {
  return {
    id: "sub-1",
    label: "English",
    languageName: "English",
    language: "en",
    forced: false,
    servable: true,
    hearingImpaired: false,
    ...overrides,
  };
}

function renderSection(tracks: SubtitleTrackOption[], onSubtitleChange = vi.fn()) {
  render(
    <SettingsSubtitlesSection
      subtitleTracks={tracks}
      activeSubtitle={null}
      onSubtitleChange={onSubtitleChange}
      subtitleOffset={0}
      onSubtitleOffsetChange={vi.fn()}
      subtitleStyle={DEFAULT_SUBTITLE_STYLE}
      onSubtitleStyleChange={vi.fn()}
    />,
  );
  return onSubtitleChange;
}

describe("SettingsSubtitlesSection", () => {
  it("leads with the human-readable language name and keeps the ISO code as secondary text", () => {
    renderSection([option()]);

    expect(screen.getByText("English")).toBeInTheDocument();
    expect(screen.getByText("en")).toBeInTheDocument();
  });

  it("badges a hearing-impaired track as SDH", () => {
    renderSection([option({ hearingImpaired: true })]);

    expect(screen.getByText(strings.player.sdh)).toBeInTheDocument();
  });

  it("renders an unservable track as a disabled row with an honest note", () => {
    const onSubtitleChange = renderSection([
      option({ id: "sub-bitmap", label: "English", servable: false }),
    ]);

    const row = screen.getByRole("button", { name: /English/ });
    expect(row).toBeDisabled();
    expect(screen.getByText(strings.player.subtitleNotSupported)).toBeInTheDocument();

    fireEvent.click(row);
    expect(onSubtitleChange).not.toHaveBeenCalled();
  });
});
