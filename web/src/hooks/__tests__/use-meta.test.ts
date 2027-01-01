import { waitFor } from "@testing-library/react";
import { onlineManager } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useChangelog } from "@/hooks/use-meta";

describe("useChangelog", () => {
  afterEach(() => onlineManager.setOnline(true));

  it("loads the bundled history even when the browser reports offline", async () => {
    onlineManager.setOnline(false);
    const { result } = renderHookWithProvider(() => useChangelog());

    await waitFor(() => expect(result.current.isPending).toBe(false));
    expect(result.current.error).toBeNull();
    const releases = result.current.data ?? [];
    expect(releases.length).toBeGreaterThan(0);
    expect(releases.every((release) => release.version.length > 0)).toBe(true);
    expect(releases.every((release) => !release.date || Number.isFinite(Date.parse(release.date)))).toBe(true);
    expect(releases.every((release) => release.sections.length > 0)).toBe(true);
  });
});
