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

function renderSection(
  tracks: SubtitleTrackOption[],
  onSubtitleChange = vi.fn(),
  activeSubtitle: string | null = null,
) {
  render(
    <SettingsSubtitlesSection
      subtitleTracks={tracks}
      activeSubtitle={activeSubtitle}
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

    expect(screen.getByText(strings.player.subtitleTextGroup)).toBeInTheDocument();
    expect(screen.getByText("English")).toBeInTheDocument();
    expect(screen.getByText("en")).toBeInTheDocument();
  });

  it("badges a hearing-impaired track as SDH", () => {
    renderSection([option({ hearingImpaired: true })]);

    expect(screen.getByText(strings.player.sdh)).toBeInTheDocument();
  });

  it("orders text subtitles before image subtitles and opens text by default when off", () => {
    renderSection([
      option({ id: "sub-pgs", label: "English PGS", language: "en", servable: false, burnable: true }),
      option({ id: "sub-srt", label: "English SRT", language: "en" }),
    ]);

    const textToggle = screen.getByRole("button", { name: strings.player.subtitleTextGroup });
    const imageToggle = screen.getByRole("button", { name: strings.player.subtitleImageGroup });
    expect(textToggle.compareDocumentPosition(imageToggle) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(textToggle).toHaveAttribute("aria-expanded", "true");
    expect(imageToggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("button", { name: /English SRT/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /English PGS/ })).not.toBeInTheDocument();

    fireEvent.click(imageToggle);
    expect(imageToggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("button", { name: /English PGS/ })).toBeInTheDocument();
  });

  it("opens the active track's group when a track is selected", () => {
    renderSection(
      [
        option({ id: "sub-srt", label: "English SRT" }),
        option({ id: "sub-pgs", label: "English PGS", servable: false, burnable: true }),
      ],
      vi.fn(),
      "sub-pgs",
    );

    expect(screen.getByRole("button", { name: strings.player.subtitleTextGroup })).toHaveAttribute(
      "aria-expanded",
      "false",
    );
    expect(screen.getByRole("button", { name: strings.player.subtitleImageGroup })).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    const selected = screen.getByRole("button", { name: /English PGS/ });
    expect(selected).toHaveAttribute("aria-pressed", "true");
    expect(selected).toBeEnabled();
  });

  it("renders a burnable bitmap track as selectable without repeating a burn-in note per row", () => {
    const onSubtitleChange = renderSection([
      option({
        id: "sub-pgs",
        label: "English",
        servable: false,
        burnable: true,
        selectable: true,
      }),
    ]);

    expect(screen.getByText(strings.player.subtitleImageGroup)).toBeInTheDocument();
    const row = screen.getByRole("button", { name: /English/ });
    expect(row).toBeEnabled();
    expect(screen.queryByText(strings.player.subtitleBurnIn)).not.toBeInTheDocument();
    fireEvent.focus(
      screen.getByRole("button", {
        name: `${strings.common.moreInfo}: ${strings.player.subtitleImageGroup}`,
      }),
    );
    expect(screen.getByRole("tooltip")).toHaveTextContent(strings.player.subtitleImageHint);
    fireEvent.click(row);
    expect(onSubtitleChange).toHaveBeenCalledWith("sub-pgs");
  });

  it("renders a burnable bitmap track disabled outside HLS with the header tooltip explaining availability", () => {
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
    fireEvent.focus(
      screen.getByRole("button", {
        name: `${strings.common.moreInfo}: ${strings.player.subtitleImageGroup}`,
      }),
    );
    expect(screen.getByRole("tooltip")).toHaveTextContent(strings.player.subtitleImageHint);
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

  it("marks the active Off row with aria-pressed", () => {
    renderSection([option()]);

    expect(screen.getByRole("button", { name: strings.player.off })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  it("shows an explicit clear control only when a shared party burn-in is active", () => {
    const onClear = vi.fn();
    const tracks = [option({ id: "sub-pgs", label: "English", servable: false, burnable: true })];
    const { rerender } = render(
      <SettingsSubtitlesSection
        subtitleTracks={tracks}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        sharedBurnTrackId="sub-pgs"
        onClearSharedBurn={onClear}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: strings.player.subtitleClearSharedBurn }));
    expect(onClear).toHaveBeenCalledTimes(1);

    rerender(
      <SettingsSubtitlesSection
        subtitleTracks={tracks}
        activeSubtitle={null}
        onSubtitleChange={vi.fn()}
        subtitleOffset={0}
        onSubtitleOffsetChange={vi.fn()}
        subtitleStyle={DEFAULT_SUBTITLE_STYLE}
        onSubtitleStyleChange={vi.fn()}
        sharedBurnTrackId={null}
        onClearSharedBurn={onClear}
      />,
    );
    expect(
      screen.queryByRole("button", { name: strings.player.subtitleClearSharedBurn }),
    ).not.toBeInTheDocument();
  });
});
