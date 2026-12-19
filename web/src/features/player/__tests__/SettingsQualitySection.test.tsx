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
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={onQualityChange}
        controllable={false}
      />,
    );

    // The ladder is transparent but not interactive — dead controls would be
    // a UX lie (the browser picks the rendition on native HLS).
    expect(screen.getByText(strings.player.qualityAutoManaged)).toBeInTheDocument();
    // The disclosure is a separate control; only the ladder buttons are inert.
    const buttons = screen
      .getAllByRole("button")
      .filter((button) => button.getAttribute("aria-expanded") === null);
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
        explanation={{ mode: "hls", reason: "codec_unsupported" }}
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
        explanation={{ mode: "direct", reason: "direct_supported" }}
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
      />,
    );

    expect(screen.queryByRole("button", { name: /1080p/ })).not.toBeInTheDocument();
    expect(screen.getByText(strings.player.directPlayNote)).toBeInTheDocument();
  });

  it("offers the contextual HDR/10-bit toggle and disables it while switching", () => {
    const onHdrChange = vi.fn();
    const { rerender } = render(
      <SettingsQualitySection
        explanation={{ mode: "hls", reason: "high_bit_depth" }}
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        hdrAvailable
        hdrEnabled={false}
        hdrKind="hdr"
        onHdrChange={onHdrChange}
      />,
    );

    const toggle = screen.getByRole("switch", { name: strings.player.hdr });
    expect(toggle).not.toBeDisabled();
    expect(toggle).toHaveAttribute("aria-checked", "false");
    fireEvent.click(toggle);
    expect(onHdrChange).toHaveBeenCalledWith(true);

    rerender(
      <SettingsQualitySection
        explanation={{ mode: "hls", reason: "high_bit_depth" }}
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        hdrAvailable
        hdrEnabled={false}
        hdrTransitioning
        hdrKind="hdr"
        onHdrChange={onHdrChange}
      />,
    );
    const switchingToggle = screen.getByRole("switch", { name: strings.player.hdr });
    expect(switchingToggle).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(switchingToggle);
    expect(onHdrChange).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status")).toHaveTextContent(strings.player.hdrSwitching);
  });

  it("labels the toggle 10-bit for high-bit-depth SDR sources", () => {
    render(
      <SettingsQualitySection
        explanation={{ mode: "hls", reason: "high_bit_depth" }}
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
        hdrAvailable
        hdrKind="tenbit"
        onHdrChange={vi.fn()}
      />,
    );
    expect(screen.getByRole("switch", { name: strings.player.tenBit })).toBeInTheDocument();
  });

  it("reveals the item-specific reason through the Why? disclosure", () => {
    render(
      <SettingsQualitySection
        explanation={{ mode: "hls", reason: "high_bit_depth" }}
        qualities={qualities}
        activeQuality="auto"
        onQualityChange={vi.fn()}
      />,
    );

    const why = screen.getByRole("button", { name: strings.player.why });
    expect(why).toHaveAttribute("aria-expanded", "false");
    // Collapsed, the disclosure must not reference a missing element.
    expect(why).not.toHaveAttribute("aria-controls");
    expect(screen.queryByText(strings.player.reasonHighBitDepth)).not.toBeInTheDocument();

    fireEvent.click(why);
    expect(why).toHaveAttribute("aria-expanded", "true");
    expect(why).toHaveAttribute("aria-controls");
    expect(screen.getByText(strings.player.reasonHighBitDepth)).toBeInTheDocument();
  });
});
