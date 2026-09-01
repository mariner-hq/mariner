import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
}));

import { SkipMarkersSection } from "../SkipMarkersSection";
import { useCurrentUser } from "@/hooks/use-auth";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { authSession } from "@/test/mocks/auth";
import { strings } from "@/lib/strings";

const currentUserMock = vi.mocked(useCurrentUser);
const resolve = createClientMocks(clientRef.current!);
const markersGetMock = resolve("items.markers.get");
const markersPutMock = resolve("items.markers.put");

/** The intro column's subtree — both columns render identical Save/Clear
 *  buttons, so the interaction has to be scoped to one column. */
function introColumn() {
  const heading = screen.getByRole("heading", { name: strings.detail.skipMarkersIntro });
  return within(heading.parentElement as HTMLElement);
}

describe("SkipMarkersSection", () => {
  beforeEach(() => {
    currentUserMock.mockReset();
    markersGetMock.mockReset();
    markersPutMock.mockReset();
  });

  it("renders nothing for a non-admin and never fires the markers GET", () => {
    currentUserMock.mockReturnValue(authSession({ is_admin: false }) as never);

    renderWithProvider(<SkipMarkersSection itemId="item-1" />);

    expect(screen.queryByRole("heading", { name: strings.detail.skipMarkers })).not.toBeInTheDocument();
    // The GET spawns whole-season background analysis server-side (D-10) — a
    // non-admin item-page visitor must not trigger it.
    expect(markersGetMock).not.toHaveBeenCalled();
  });

  it("holds the markers query while the current user is still loading", () => {
    currentUserMock.mockReturnValue({ data: undefined, error: undefined, isLoading: true } as never);

    renderWithProvider(<SkipMarkersSection itemId="item-1" />);

    expect(markersGetMock).not.toHaveBeenCalled();
  });

  it("renders for an admin and saves only the intro fields when Save is clicked", async () => {
    currentUserMock.mockReturnValue(authSession() as never);
    markersGetMock.mockResolvedValue(apiOk({ markers: [], analysis_status: "completed" }));

    renderWithProvider(<SkipMarkersSection itemId="item-1" />);

    expect(screen.getByRole("heading", { name: strings.detail.skipMarkers })).toBeInTheDocument();
    fireEvent.change(introColumn().getByLabelText("Intro start (seconds)"), { target: { value: "60" } });
    fireEvent.change(introColumn().getByLabelText("Intro end (seconds)"), { target: { value: "90" } });
    fireEvent.click(introColumn().getByRole("button", { name: strings.detail.save }));

    await waitFor(() => {
      // Exact body: the typed numbers as numbers, and no credits key at all.
      expect(markersPutMock).toHaveBeenCalledWith("item-1", {
        intro: { start_seconds: 60, end_seconds: 90 },
      });
    });
  });

  it("clears the manual intro with { intro: null } only", async () => {
    currentUserMock.mockReturnValue(authSession() as never);
    markersGetMock.mockResolvedValue(apiOk({ markers: [], analysis_status: "completed" }));

    renderWithProvider(<SkipMarkersSection itemId="item-1" />);

    fireEvent.click(introColumn().getByRole("button", { name: strings.detail.clear }));

    await waitFor(() => {
      expect(markersPutMock).toHaveBeenCalledWith("item-1", { intro: null });
    });
  });
});
