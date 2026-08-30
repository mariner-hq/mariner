import { describe, expect, it } from "vitest";
import type { Level } from "hls.js";

import { AUTO_QUALITY_ID } from "@/features/player/hooks/use-player";
import { qualityOptions, qualityOptionsFromTiers } from "@/features/player/lib/quality-options";
import { strings } from "@/lib/strings";

function level(height: number, bitrate = 2_800_000, name?: string) {
  return { height, bitrate, name } as unknown as Level;
}

describe("qualityOptions", () => {
  it("lists Auto first, then one option per parsed rendition", () => {
    const options = qualityOptions([level(1080, 5_000_000), level(720, 2_800_000), level(480, 1_400_000)]);
    expect(options).toHaveLength(4);
    expect(options[0]).toMatchObject({ id: AUTO_QUALITY_ID, label: strings.player.auto });
    expect(options[1]).toMatchObject({ id: "0", label: "1080p", bitrate: "5.0 Mbps" });
    expect(options[2]).toMatchObject({ id: "1", label: "720p", bitrate: "2.8 Mbps" });
    expect(options[3]).toMatchObject({ id: "2", label: "480p" });
  });

  it("drops renditions without a parsed height (the hls.js 'source' name fallback)", () => {
    // A single sub-480p tier has no RESOLUTION in the master — hls.js names it
    // after the variant directory ("source"). It is not a quality choice.
    const options = qualityOptions([level(0, 2_000_000, "source")]);
    expect(options).toHaveLength(1);
    expect(options[0]).toMatchObject({ id: AUTO_QUALITY_ID, label: strings.player.auto });
  });

  it("keeps level indices stable when a middle rendition is unlabeled", () => {
    const options = qualityOptions([level(720, 2_800_000), level(0, 1_000_000, "source"), level(480, 1_400_000)]);
    // The skipped level keeps its original hls.js index out of the list, but
    // the surviving renditions' ids must still match their real level indices.
    expect(options.map((option) => option.id)).toEqual([AUTO_QUALITY_ID, "0", "2"]);
  });
});

describe("qualityOptionsFromTiers", () => {
  it("lists Auto first, then the ladder tiers", () => {
    const options = qualityOptionsFromTiers(["720p", "480p"]);
    expect(options).toHaveLength(3);
    expect(options[1]).toMatchObject({ id: "0", label: "720p", bitrate: "2.8 Mbps" });
    expect(options[2]).toMatchObject({ id: "1", label: "480p", bitrate: "1.4 Mbps" });
  });

  it("drops the placeholder source tier so a single-tier session shows Auto only", () => {
    const options = qualityOptionsFromTiers(["source"]);
    expect(options).toHaveLength(1);
    expect(options[0]).toMatchObject({ id: AUTO_QUALITY_ID, label: strings.player.auto });
  });
});
