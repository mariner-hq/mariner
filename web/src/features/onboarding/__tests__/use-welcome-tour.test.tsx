import { act, renderHook, waitFor } from "@testing-library/react";
import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useWelcomeTour } from "@/features/onboarding/hooks/use-welcome-tour";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";
import { TOUR_STEPS } from "@/features/onboarding/lib/tour-steps";
import { profileKeys } from "@/lib/query-keys";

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

/** Full registry snapshot — the hidden tour key defaults to false. */
function snapshot(completed = false) {
  return {
    preferences: [
      {
        key: TOUR_COMPLETION_KEY,
        value: completed,
        source: completed ? "profile" : "default",
        kind: "bool",
        section: "onboarding",
        hidden: true,
      },
    ],
  };
}

beforeEach(() => {
  prefsGet.mockReset();
  prefPut.mockReset();
  prefPut.mockResolvedValue(apiOk({ key: TOUR_COMPLETION_KEY, value: true, source: "profile", applied: true }));
});

describe("useWelcomeTour", () => {
  it("releases settled retries and retains one dismissal", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));
    prefPut.mockRejectedValue(new Error("offline"));
    const cache = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    );
    const { result, unmount } = renderHook(() => useWelcomeTour("p1"), { wrapper });
    await waitFor(() => expect(result.current.active).toBe(true));
    for (let count = 1; count <= 3; count++) {
      act(() => result.current.finish());
      await waitFor(() => expect(prefPut).toHaveBeenCalledTimes(count));
      await waitFor(() => expect(result.current.saveError).toBe(true));
    }
    unmount();
    await waitFor(() => expect(cache.getMutationCache().getAll()).toHaveLength(0));
    expect(cache.getQueryData(profileKeys.tourDismissal("p1"))).toBe("error");
    cache.clear();
  });

  it("stays closed while preferences are still loading", () => {
    prefsGet.mockReturnValue(new Promise(() => {}));

    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));

    expect(result.current.active).toBe(false);
  });

  it("opens once preferences load, when not completed", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));

    await waitFor(() => expect(result.current.active).toBe(true));
    expect(result.current.stepCount).toBe(TOUR_STEPS.length);
  });

  it("never opens when the account has completed the tour", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(true)));

    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(result.current.active).toBe(false);
  });

  it("persists completion and closes on finish", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.finish());

    await waitFor(() => expect(result.current.active).toBe(false));
    expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }, { signal: expect.any(AbortSignal) });
  });

  it("remains dismissed with a save error when the completion write fails", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));
    prefPut.mockRejectedValue({ code: "network", message: "offline" });

    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.finish());

    await waitFor(() => expect(result.current.saveError).toBe(true));
    expect(result.current.active).toBe(false);
  });

  it("dismisses even if the save never resolves", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));
    prefPut.mockReturnValue(new Promise(() => {}));
    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));
    await waitFor(() => expect(result.current.active).toBe(true));
    act(() => result.current.finish());
    await waitFor(() => expect(result.current.active).toBe(false));
  });

  it("does not infer first run from an absent preference", async () => {
    prefsGet.mockResolvedValue(apiOk({ preferences: [] }));
    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));
    await act(async () => {});
    expect(result.current.active).toBe(false);
  });

  it("keeps a failed dismissal on return to Home without replaying it for another profile", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));
    prefPut.mockRejectedValue(new Error("offline"));
    const cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    );
    const first = renderHook(() => useWelcomeTour("p1"), { wrapper });
    await waitFor(() => expect(first.result.current.active).toBe(true));
    try {
      onlineManager.setOnline(false);
      act(() => first.result.current.finish());
      await waitFor(() => expect(first.result.current.saveError).toBe(true));
      first.unmount();
      const returning = renderHook(() => useWelcomeTour("p1"), { wrapper });
      expect(returning.result.current.active).toBe(false);
      expect(returning.result.current.saveError).toBe(true);
      returning.unmount();
      onlineManager.setOnline(true);
      const other = renderHook(() => useWelcomeTour("p2"), { wrapper });
      await waitFor(() => expect(other.result.current.active).toBe(true));
      expect(other.result.current.saveError).toBe(false);
      expect(prefPut).toHaveBeenCalledOnce();
    } finally {
      onlineManager.setOnline(true);
      cache.clear();
    }
  });

  it("clamps step navigation at both ends", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour("p1"));
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.back());
    expect(result.current.stepIndex).toBe(0);

    for (let i = 0; i < TOUR_STEPS.length + 2; i += 1) {
      act(() => result.current.next());
    }
    expect(result.current.stepIndex).toBe(TOUR_STEPS.length - 1);
  });

  it("restarts at the first step when the tour reopens", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );

    const { result } = renderHook(() => useWelcomeTour("p1"), { wrapper });
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => {
      result.current.next();
      result.current.next();
    });
    expect(result.current.stepIndex).toBe(2);

    act(() => {
      queryClient.setQueryData(profileKeys.preferences, snapshot(true).preferences);
    });
    await waitFor(() => expect(result.current.active).toBe(false));

    act(() => {
      queryClient.setQueryData(profileKeys.preferences, snapshot().preferences);
    });
    await waitFor(() => expect(result.current.active).toBe(true));
    expect(result.current.stepIndex).toBe(0);
  });
});
