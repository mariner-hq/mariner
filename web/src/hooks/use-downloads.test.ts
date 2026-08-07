import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useDownloadOptions, useDownloads } from "@/hooks/use-downloads";

describe("use-download hooks", () => {
  it("useDownloads returns the download queue", () => {
    const { result } = renderHookWithProvider(() => useDownloads());
    const downloads = result.current.data ?? [];
    expect(downloads.length).toBeGreaterThan(0);
  });

  it("useDownloadOptions returns quality and device choices", () => {
    const { result } = renderHookWithProvider(() => useDownloadOptions());
    expect(result.current.data?.qualities.length).toBeGreaterThan(0);
    expect(result.current.data?.devices).toBeDefined();
  });
});
