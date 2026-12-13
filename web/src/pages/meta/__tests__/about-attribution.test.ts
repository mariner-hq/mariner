import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { strings } from "@/lib/strings";

const REPO_ROOT = path.resolve(process.cwd(), "..");
const NOTICE = readFileSync(path.join(REPO_ROOT, "NOTICE"), "utf8");
const PROVIDER_ASSETS = path.resolve(process.cwd(), "public", "providers");

describe("provider attribution", () => {
  it("keeps the repo NOTICE in step with the About page", () => {
    expect(NOTICE).toContain(strings.about.tmdb.notice);
    expect(NOTICE).toContain(strings.about.tvdb.notice);
    expect(NOTICE).toContain(strings.about.tvmaze.notice);
    expect(NOTICE).toContain(strings.about.subdl.notice);
    expect(NOTICE).toContain(
      `${strings.about.opensubtitles.creditPrefix} ${strings.about.opensubtitles.linkLabel}`,
    );
    expect(NOTICE).toContain(strings.about.tvmaze.licenseUrl);
    expect(NOTICE).toContain(strings.about.musicbrainz.licenseUrl);
  });

  it("ships every bundled provider logo", () => {
    for (const file of [
      "tmdb.svg",
      "tvdb.png",
      "tvmaze.png",
      "musicbrainz.svg",
      "subdl.png",
      "wikipedia.png",
    ]) {
      expect(existsSync(path.join(PROVIDER_ASSETS, file))).toBe(true);
    }
  });
});
