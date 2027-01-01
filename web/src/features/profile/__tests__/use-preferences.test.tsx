import { act, waitFor } from "@testing-library/react";
import { useQueryClient } from "@tanstack/react-query";
import { profileKeys } from "@/lib/query-keys";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import {
  usePreferences,
  usePreferenceEdit,
} from "@/features/profile/hooks/use-preferences";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);
const prefsGet = mocks("me.preferences.get");
const prefPut = mocks("me.preferences.update.put");
const prefDelete = mocks("me.preferences.deleteById.delete");

const KEY = "playback.default_volume";

function snapshot(value: unknown) {
  return {
    preferences: [{ key: KEY, value, source: "default", kind: "percent", section: "playback" }],
  };
}

function useHarness() {
  return {
    prefs: usePreferences(),
    set: usePreferenceEdit(KEY),
  };
}

beforeEach(() => {
  prefsGet.mockReset();
  prefPut.mockReset();
  prefDelete.mockReset();
});

describe("usePreferences", () => {
  it.each(["success", "failure"])("discards late %s and a queued reset after viewer replacement", async outcome => {
    prefsGet.mockResolvedValue(apiOk(snapshot(70)));
    let finish = () => {};
    prefPut.mockReturnValueOnce(new Promise<unknown>((resolve, reject) => {
      finish = () => outcome === "success"
        ? resolve(apiOk({ key: KEY, value: 33, source: "profile", applied: true }))
        : reject(new Error("offline"));
    }));
    const { result, unmount } = renderHookWithProvider(() => ({ ...useHarness(), cache: useQueryClient() }));
    await waitFor(() => expect(result.current.prefs.isSuccess).toBe(true));
    const cache = result.current.cache;
    act(() => {
      result.current.set.mutate({ value: 33 });
      result.current.set.mutate({ reset: true });
    });
    await waitFor(() => expect(prefPut).toHaveBeenCalledOnce());
    unmount();
    cache.removeQueries({ queryKey: profileKeys.preferences });
    cache.setQueryData(profileKeys.preferences, snapshot(90).preferences);
    finish();
    await waitFor(() => expect(cache.isMutating()).toBe(0));
    expect(cache.getQueryData(profileKeys.preferences)).toEqual(snapshot(90).preferences);
    expect(prefDelete).not.toHaveBeenCalled();
  });

  it("orders edits of one key and rolls a failed second write back to the acknowledged value", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(70)));
    let finish = () => {};
    prefPut.mockReturnValueOnce(new Promise<unknown>((resolve) => {
      finish = () => resolve(apiOk({ key: KEY, value: 33, source: "profile", applied: true }));
    })).mockRejectedValueOnce(new Error("second write failed"));
    const { result } = renderHookWithProvider(() => useHarness());
    await waitFor(() => expect(result.current.prefs.isSuccess).toBe(true));
    act(() => {
      result.current.set.mutate({ value: 33 });
      result.current.set.mutate({ value: 44 });
    });
    await waitFor(() => expect(result.current.prefs.data?.[0]?.value).toBe(33));
    expect(prefPut).toHaveBeenCalledTimes(1);
    finish();
    await waitFor(() => expect(result.current.set.isError).toBe(true));
    expect(prefPut).toHaveBeenCalledTimes(2);
    expect(result.current.prefs.data?.[0]?.value).toBe(33);
  });

  it("optimistically writes the value and keeps it on success", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(70)));
    let resolvePut!: (value: unknown) => void;
    prefPut.mockReturnValue(new Promise((resolve) => (resolvePut = resolve)));

    const { result } = renderHookWithProvider(() => useHarness());
    await waitFor(() => expect(result.current.prefs.isSuccess).toBe(true));

    act(() => {
      result.current.set.mutate({ value: 33 });
    });

    await waitFor(() => {
      const pref = result.current.prefs.data?.find((p) => p.key === KEY);
      expect(pref?.value).toBe(33);
      expect(pref?.source).toBe("profile");
    });

    resolvePut(apiOk({ key: KEY, value: 33, source: "profile", applied: true }));
    await waitFor(() => expect(result.current.set.isSuccess).toBe(true));
  });

  it("rolls the cache back when the write fails", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(70)));
    prefPut.mockRejectedValue({ code: "unprocessable_entity", message: "bad" });

    const { result } = renderHookWithProvider(() => useHarness());
    await waitFor(() => expect(result.current.prefs.isSuccess).toBe(true));

    act(() => {
      result.current.set.mutate({ value: 999 });
    });

    await waitFor(() => expect(result.current.set.isError).toBe(true));
    const pref = result.current.prefs.data?.find((p) => p.key === KEY);
    expect(pref?.value).toBe(70);
    expect(pref?.source).toBe("default");
  });

  it("writes the default back on reset", async () => {
    prefsGet.mockResolvedValue(
      apiOk({
        preferences: [
          { key: KEY, value: 33, source: "profile", kind: "percent", section: "playback" },
        ],
      }),
    );
    prefDelete.mockResolvedValue(apiOk({ key: KEY, value: 70, source: "default", applied: true }));

    const { result } = renderHookWithProvider(() => useHarness());
    await waitFor(() => expect(result.current.prefs.isSuccess).toBe(true));

    act(() => {
      result.current.set.mutate({ reset: true });
    });

    await waitFor(() => {
      const pref = result.current.prefs.data?.find((p) => p.key === KEY);
      expect(pref?.value).toBe(70);
      expect(pref?.source).toBe("default");
    });
  });
});
