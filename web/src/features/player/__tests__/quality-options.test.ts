import { describe, expect, it } from "vitest";
import type { Level } from "hls.js";

import { AUTO_QUALITY_ID } from "@/features/player/hooks/use-player";
import { qualityOptions, qualityOptionsFromTiers } from "@/features/player/lib/quality-options";
import { strings } from "@/lib/strings";

describe("qualityOptions", () => {
  it("always leads with the Auto option, even for an empty level list", () => {
    const options = qualityOptions([]);
    expect(options).toHaveLength(1);
    expect(options[0]).toMatchObject({
      id: AUTO_QUALITY_ID,
      label: strings.player.auto,
      bitrate: "",
    });
    expect(options[0].description).toBe(strings.player.recommended);
  });

  it("labels renditions by height and formats the bitrate in Mbps", () => {
    const options = qualityOptions([
      { height: 1080, bitrate: 5_000_000, name: "high" } as Level,
      { height: 0, bitrate: 0, name: "low" } as Level,
    ]);
    expect(options[1]).toMatchObject({ id: "0", label: "1080p", bitrate: "5.0 Mbps" });
    // No height → fall back to the playlist name, no bitrate label.
    expect(options[2]).toMatchObject({ id: "1", label: "low", bitrate: "" });
  });
});

describe("qualityOptionsFromTiers", () => {
  it("maps ladder tiers to their MAR-031 bitrate labels", () => {
    const options = qualityOptionsFromTiers(["1080p", "720p", "480p"]);
    expect(options[0].id).toBe(AUTO_QUALITY_ID);
    expect(options[1]).toMatchObject({ id: "0", label: "1080p", bitrate: "5.0 Mbps" });
    expect(options[2]).toMatchObject({ id: "1", label: "720p", bitrate: "2.8 Mbps" });
    expect(options[3]).toMatchObject({ id: "2", label: "480p", bitrate: "1.4 Mbps" });
  });

  it("leaves unknown tiers without a bitrate label", () => {
    const options = qualityOptionsFromTiers(["4k-custom"]);
    expect(options[1]).toMatchObject({ id: "0", label: "4k-custom", bitrate: "" });
  });
});
