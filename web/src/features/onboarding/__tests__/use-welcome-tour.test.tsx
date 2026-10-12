import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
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

/** A full preference snapshot — the registry always includes the hidden tour
 *  key, defaulting to false, which is what the optimistic write flips. */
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
  it("stays closed while preferences are still loading", () => {
    prefsGet.mockReturnValue(new Promise(() => {}));

    const { result } = renderHookWithProvider(() => useWelcomeTour());

    expect(result.current.active).toBe(false);
  });

  it("opens once preferences load, when not completed", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour());

    await waitFor(() => expect(result.current.active).toBe(true));
    expect(result.current.stepCount).toBe(TOUR_STEPS.length);
  });

  it("never opens when the account has completed the tour", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(true)));

    const { result } = renderHookWithProvider(() => useWelcomeTour());
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(result.current.active).toBe(false);
  });

  it("persists completion and closes on finish", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour());
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.finish());

    await waitFor(() => expect(result.current.active).toBe(false));
    expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true });
  });

  it("reopens with a save error when the completion write fails", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));
    prefPut.mockRejectedValue({ code: "network", message: "offline" });

    const { result } = renderHookWithProvider(() => useWelcomeTour());
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.finish());

    // The optimistic close rolls back on failure, so the tour returns and the
    // user is told the save failed rather than losing completion silently.
    await waitFor(() => expect(result.current.saveError).toBe(true));
    expect(result.current.active).toBe(true);
  });

  it("clamps step navigation at both ends", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour());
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

    const { result } = renderHook(() => useWelcomeTour(), { wrapper });
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => {
      result.current.next();
      result.current.next();
    });
    expect(result.current.stepIndex).toBe(2);

    // Completing the tour closes it…
    act(() => {
      queryClient.setQueryData(profileKeys.preferences, snapshot(true).preferences);
    });
    await waitFor(() => expect(result.current.active).toBe(false));

    // …and reopening it (the replay reset) starts again from the first step.
    act(() => {
      queryClient.setQueryData(profileKeys.preferences, snapshot().preferences);
    });
    await waitFor(() => expect(result.current.active).toBe(true));
    expect(result.current.stepIndex).toBe(0);
  });
});
