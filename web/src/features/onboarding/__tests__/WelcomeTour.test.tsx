import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import { WelcomeTour } from "@/features/onboarding/WelcomeTour";
import { TOUR_COMPLETION_KEY } from "@/features/onboarding/lib/tour-preference";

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

beforeEach(() => {
  prefsGet.mockReset();
  prefPut.mockReset();
  prefPut.mockResolvedValue(apiOk({ key: TOUR_COMPLETION_KEY, value: true, source: "profile", applied: true }));
  prefsGet.mockResolvedValue(apiOk({ preferences: [] }));
});

describe("WelcomeTour", () => {
  it("walks through the anchored steps and finishes", async () => {
    renderWithProvider(<WelcomeTour enabled />);

    expect(await screen.findByText(strings.tour.steps.featured.title)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.continueWatching.title)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.tour.back }));
    expect(screen.getByText(strings.tour.steps.featured.title)).toBeInTheDocument();

    // Advance through the middle steps to the last one.
    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.continueWatching.title)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.search.title)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.nav.title)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.profile.title)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.tour.done }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }));
  });

  it("skips and persists completion", async () => {
    renderWithProvider(<WelcomeTour enabled />);
    await screen.findByText(strings.tour.steps.featured.title);

    fireEvent.click(screen.getByRole("button", { name: strings.tour.skip }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }));
  });

  it("closes on Escape", async () => {
    renderWithProvider(<WelcomeTour enabled />);
    await screen.findByText(strings.tour.steps.featured.title);

    act(() => {
      fireEvent.keyDown(document, { key: "Escape" });
    });

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }));
  });

  it("renders nothing when the account already completed it", async () => {
    prefsGet.mockResolvedValue(
      apiOk({
        preferences: [
          {
            key: TOUR_COMPLETION_KEY,
            value: true,
            source: "profile",
            kind: "bool",
            section: "onboarding",
            hidden: true,
          },
        ],
      }),
    );

    renderWithProvider(<WelcomeTour enabled />);
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(screen.queryByText(strings.tour.steps.featured.title)).not.toBeInTheDocument();
  });
});
