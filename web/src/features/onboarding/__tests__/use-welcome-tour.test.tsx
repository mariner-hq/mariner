import { act, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useWelcomeTour } from "@/features/onboarding/hooks/use-welcome-tour";
import { TOUR_COMPLETION_KEY } from "@/features/onboarding/lib/tour-preference";
import { TOUR_STEPS } from "@/features/onboarding/lib/tour-steps";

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

/** A preference snapshot; `completed === undefined` means the key is absent
 *  (the registry default of false). */
function snapshot(completed?: boolean) {
  return {
    preferences:
      completed === undefined
        ? []
        : [
            {
              key: TOUR_COMPLETION_KEY,
              value: completed,
              source: "profile",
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

    const { result } = renderHookWithProvider(() => useWelcomeTour(true));

    expect(result.current.active).toBe(false);
  });

  it("opens once preferences load, when enabled and not completed", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour(true));

    await waitFor(() => expect(result.current.active).toBe(true));
    expect(result.current.stepCount).toBe(TOUR_STEPS.length);
  });

  it("never opens when the account has completed the tour", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(true)));

    const { result } = renderHookWithProvider(() => useWelcomeTour(true));
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(result.current.active).toBe(false);
  });

  it("stays closed when the surface is not ready", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour(false));
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(result.current.active).toBe(false);
  });

  it("persists completion and dismisses on finish", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour(true));
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.finish());

    expect(result.current.active).toBe(false);
    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }));
  });

  it("clamps step navigation at both ends", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot()));

    const { result } = renderHookWithProvider(() => useWelcomeTour(true));
    await waitFor(() => expect(result.current.active).toBe(true));

    act(() => result.current.back());
    expect(result.current.stepIndex).toBe(0);

    for (let i = 0; i < TOUR_STEPS.length + 2; i += 1) {
      act(() => result.current.next());
    }
    expect(result.current.stepIndex).toBe(TOUR_STEPS.length - 1);
  });
});
