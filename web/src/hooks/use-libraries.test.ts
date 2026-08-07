import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useDetectedFolders, useLibraries, useLibrary } from "@/hooks/use-libraries";

describe("use-library hooks", () => {
  it("useLibraries returns the fixture libraries", () => {
    const { result } = renderHookWithProvider(() => useLibraries());
    const libraries = result.current.data ?? [];
    expect(libraries.length).toBeGreaterThan(0);
    expect(libraries.some((lib) => lib.type === "movie")).toBe(true);
  });

  it("useLibrary resolves one library by id", () => {
    const { result } = renderHookWithProvider(() => useLibrary("lib-movies"));
    expect(result.current.data?.id).toBe("lib-movies");
  });

  it("useDetectedFolders returns the detected media folders", () => {
    const { result } = renderHookWithProvider(() => useDetectedFolders());
    const folders = result.current.data ?? [];
    expect(folders.length).toBeGreaterThan(0);
    expect(folders.every((folder) => folder.path.length > 0)).toBe(true);
  });
});
