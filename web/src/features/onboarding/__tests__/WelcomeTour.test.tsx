import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import { WelcomeTour } from "@/features/onboarding/WelcomeTour";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";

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
  prefsGet.mockResolvedValue(apiOk(snapshot()));
});

describe("WelcomeTour", () => {
  it("keeps the illustrations non-interactive throughout the tour", async () => {
    renderWithProvider(<WelcomeTour profileId="p1" />);

    expect(await screen.findByText(strings.tour.steps.welcome.body)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.browse.title)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.tour.back }));
    expect(screen.getByText(strings.tour.steps.welcome.body)).toBeInTheDocument();

    for (const key of ["browse", "search", "room", "profile"] as const) {
      fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
      expect(screen.getByText(strings.tour.steps[key].title)).toBeInTheDocument();
      expect(screen.queryByRole("searchbox")).not.toBeInTheDocument();
      expect(screen.queryByRole("radiogroup")).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: strings.home.watchTogether })).not.toBeInTheDocument();
    }
    fireEvent.click(screen.getByRole("button", { name: strings.tour.done }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }, { signal: expect.any(AbortSignal) }));
  });

  it("skips and persists completion", async () => {
    renderWithProvider(<WelcomeTour profileId="p1" />);
    await screen.findByText(strings.tour.steps.welcome.body);

    fireEvent.click(screen.getByRole("button", { name: strings.tour.skip }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }, { signal: expect.any(AbortSignal) }));
  });

  it("closes on Escape", async () => {
    renderWithProvider(<WelcomeTour profileId="p1" />);
    await screen.findByText(strings.tour.steps.welcome.body);

    act(() => {
      fireEvent.keyDown(document, { key: "Escape" });
    });

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }, { signal: expect.any(AbortSignal) }));
  });

  it("renders nothing when the account already completed it", async () => {
    prefsGet.mockResolvedValue(apiOk(snapshot(true)));

    renderWithProvider(<WelcomeTour profileId="p1" />);
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(screen.queryByText(strings.tour.steps.welcome.body)).not.toBeInTheDocument();
  });
});
