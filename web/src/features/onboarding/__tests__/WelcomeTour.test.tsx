import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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

const RECT = {
  top: 100,
  left: 120,
  width: 300,
  height: 200,
  right: 420,
  bottom: 300,
  x: 120,
  y: 100,
  toJSON: () => ({}),
} as DOMRect;

beforeEach(() => {
  prefsGet.mockReset();
  prefPut.mockReset();
  prefPut.mockResolvedValue(apiOk({ key: TOUR_COMPLETION_KEY, value: true, source: "profile", applied: true }));
  prefsGet.mockResolvedValue(
    apiOk({
      preferences: [
        {
          key: TOUR_COMPLETION_KEY,
          value: false,
          source: "default",
          kind: "bool",
          section: "onboarding",
          hidden: true,
        },
      ],
    }),
  );
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("WelcomeTour", () => {
  it("walks through the steps and finishes", async () => {
    renderWithProvider(<WelcomeTour />);

    expect(await screen.findByText(strings.tour.steps.featured.title)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.tour.next }));
    expect(screen.getByText(strings.tour.steps.continueWatching.title)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.tour.back }));
    expect(screen.getByText(strings.tour.steps.featured.title)).toBeInTheDocument();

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
    renderWithProvider(<WelcomeTour />);
    await screen.findByText(strings.tour.steps.featured.title);

    fireEvent.click(screen.getByRole("button", { name: strings.tour.skip }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }));
  });

  it("closes on Escape", async () => {
    renderWithProvider(<WelcomeTour />);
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

    renderWithProvider(<WelcomeTour />);
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());

    await act(async () => {});
    expect(screen.queryByText(strings.tour.steps.featured.title)).not.toBeInTheDocument();
  });

  it("anchors the spotlight and callout to a real target element", async () => {
    // jsdom does no layout: stub the measurement APIs so the target resolves
    // and the anchor path (not the centered fallback) executes.
    const target = document.createElement("section");
    target.setAttribute("data-tour", "featured");
    document.body.appendChild(target);
    vi.spyOn(Element.prototype, "getClientRects").mockReturnValue({
      length: 1,
    } as unknown as DOMRectList);
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(RECT);

    renderWithProvider(<WelcomeTour />);
    await screen.findByText(strings.tour.steps.featured.title);

    await waitFor(() => {
      const spotlight = document.querySelector<HTMLElement>(".tour-spotlight");
      expect(spotlight).not.toBeNull();
      expect(spotlight?.style.getPropertyValue("--tour-top")).toBe("92px");
      expect(spotlight?.style.getPropertyValue("--tour-left")).toBe("112px");
      expect(spotlight?.style.getPropertyValue("--tour-width")).toBe("316px");
      expect(spotlight?.style.getPropertyValue("--tour-height")).toBe("216px");
    });

    // The callout is anchored (Floating UI fixed strategy), not centered.
    const dialog = screen.getByRole("dialog", { name: strings.tour.steps.featured.title });
    expect(dialog.style.position).toBe("fixed");
  });
});
