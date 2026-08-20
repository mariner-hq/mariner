import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

import { SettingsQualitySection } from "@/features/player/components/SettingsQualitySection";
import { strings } from "@/lib/strings";

const qualities = [
  { id: "auto", label: strings.player.auto, bitrate: "", description: strings.player.recommended },
  { id: "0", label: "1080p", bitrate: "5.0 Mbps" },
  { id: "1", label: "720p", bitrate: "2.8 Mbps" },
];

describe("SettingsQualitySection", () => {
  it("disables the ladder on Safari-native HLS (no hls.js to switch levels)", () => {
    const onQualityChange = vi.fn();
    render(
      <SettingsQualitySection
        mode="hls"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={onQualityChange}
        controllable={false}
      />,
    );

    // The ladder is transparent but not interactive — dead controls would be
    // a UX lie (the browser picks the rendition on native HLS).
    expect(screen.getByText(strings.player.qualityAutoManaged)).toBeInTheDocument();
    const buttons = screen.getAllByRole("button");
    expect(buttons.length).toBeGreaterThan(0);
    for (const button of buttons) {
      // Natively disabled — the native state conveys it to AT (aria-disabled
      // would be redundant on a real disabled button).
      expect(button).toBeDisabled();
    }
    fireEvent.click(buttons[0]);
    expect(onQualityChange).not.toHaveBeenCalled();
  });

  it("renders an interactive ladder when hls.js drives playback", () => {
    const onQualityChange = vi.fn();
    render(
      <SettingsQualitySection
        mode="hls"
        qualities={qualities}
        activeQuality="0"
        onQualityChange={onQualityChange}
        controllable
      />,
    );

    expect(screen.queryByText(strings.player.qualityAutoManaged)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /1080p/ }));
    expect(onQualityChange).toHaveBeenCalledWith("0");
  });

  it("hides the ladder entirely for direct play", () => {
    render(
      <SettingsQualitySection
        mode="direct"
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
      />,
    );

    expect(screen.queryByRole("button", { name: /1080p/ })).not.toBeInTheDocument();
    expect(screen.getByText(strings.player.directPlayNote)).toBeInTheDocument();
  });
});
