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
    burnable: false,
    selectable: true,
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

  it("renders a burnable bitmap track as selectable with the burn-in note during HLS", () => {
    const onSubtitleChange = renderSection([
      option({
        id: "sub-pgs",
        label: "English",
        servable: false,
        burnable: true,
        selectable: true,
      }),
    ]);

    const row = screen.getByRole("button", { name: /English/ });
    expect(row).toBeEnabled();
    expect(screen.getByText(strings.player.subtitleBurnIn)).toBeInTheDocument();
    fireEvent.click(row);
    expect(onSubtitleChange).toHaveBeenCalledWith("sub-pgs");
  });

  it("renders a burnable bitmap track disabled with the unavailable note outside HLS", () => {
    renderSection([
      option({
        id: "sub-pgs",
        label: "English",
        servable: false,
        burnable: true,
        selectable: false,
      }),
    ]);

    expect(screen.getByRole("button", { name: /English/ })).toBeDisabled();
    expect(screen.getByText(strings.player.subtitleBurnInUnavailable)).toBeInTheDocument();
  });

  it("renders an unservable track as a disabled row with an honest note", () => {
    const onSubtitleChange = renderSection([
      option({ id: "sub-bitmap", label: "English", servable: false, burnable: false, selectable: false }),
    ]);

    const row = screen.getByRole("button", { name: /English/ });
    expect(row).toBeDisabled();
    expect(screen.getByText(strings.player.subtitleNotSupported)).toBeInTheDocument();

    fireEvent.click(row);
    expect(onSubtitleChange).not.toHaveBeenCalled();
  });
});
