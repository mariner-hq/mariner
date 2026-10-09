import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { authSession } from "@/test/mocks/auth";
import { useCurrentUser } from "@/hooks/use-auth";
import { ProfilePage } from "@/features/profile/ProfilePage";
import { strings } from "@/lib/strings";
import { TOUR_COMPLETION_KEY } from "@/features/onboarding/lib/tour-preference";
import type * as TanStackRouter from "@tanstack/react-router";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
vi.mock("@/hooks/use-auth", () => ({ useCurrentUser: vi.fn() }));

const { navigateRef } = vi.hoisted(() => ({ navigateRef: { current: vi.fn() } }));
vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigateRef.current };
});

const mocks = createClientMocksFromRef(clientRef);
const prefsGet = mocks("me.preferences.get");
const prefPut = mocks("me.preferences.update.put");
const statsGet = mocks("me.stats.get");
const sessionsGet = mocks("me.sessions.get");

const PREFS = {
  preferences: [
    { key: "playback.autoplay_next", value: true, source: "default", kind: "bool", section: "playback" },
    { key: "playback.next_up_wait", value: 10, source: "default", kind: "int", section: "playback", min: 0, max: 30 },
    { key: "playback.resume_behaviour", value: "ask", source: "default", kind: "oneof", section: "playback", options: ["ask", "resume", "restart"] },
    { key: "playback.default_volume", value: 70, source: "default", kind: "percent", section: "playback" },
    { key: "playback.future_key", value: "x", source: "default", kind: "mystery", section: "playback" },
    { key: "subtitles.default_mode", value: "always", source: "default", kind: "oneof", section: "subtitles", options: ["off", "always", "foreign_audio"] },
    { key: "subtitles.preferred_language", value: "", source: "default", kind: "language", section: "subtitles" },
    { key: "subtitles.prefer_forced", value: false, source: "default", kind: "bool", section: "subtitles" },
  ],
};

beforeEach(() => {
  prefsGet.mockReset();
  prefPut.mockReset();
  statsGet.mockReset();
  sessionsGet.mockReset();
  navigateRef.current.mockReset();
  prefPut.mockResolvedValue(
    apiOk({ key: TOUR_COMPLETION_KEY, value: false, source: "default", applied: true }),
  );
  vi.mocked(useCurrentUser).mockReturnValue(
    authSession({ username: "alice", display_name: "Alice", kind: "kid" }) as never,
  );
  prefsGet.mockResolvedValue(apiOk(PREFS));
  statsGet.mockResolvedValue(
    apiOk({ total_watched_seconds: 0, total_completed_items: 0, monthly: [] }),
  );
  sessionsGet.mockResolvedValue(apiOk([]));
});

describe("ProfilePage", () => {
  it("renders every registered preference, including an unlabelled one", async () => {
    renderWithProvider(<ProfilePage />);

    expect(await screen.findByText("Autoplay next episode")).toBeInTheDocument();
    expect(screen.getByText("Default volume")).toBeInTheDocument();
    expect(screen.getByText("Prefer forced subtitles")).toBeInTheDocument();
    // A new backend key is shown raw — never dropped.
    expect(screen.getByText("playback.future_key")).toBeInTheDocument();
  });

  it("disables the next-episode wait control while autoplay is off", async () => {
    prefsGet.mockResolvedValue(
      apiOk({
        preferences: [
          { key: "playback.autoplay_next", value: false, source: "profile", kind: "bool", section: "playback" },
          { key: "playback.next_up_wait", value: 10, source: "profile", kind: "int", section: "playback", min: 0, max: 30 },
        ],
      }),
    );
    renderWithProvider(<ProfilePage />);

    const wait = await screen.findByRole("slider", {
      name: strings.profile.preferences.labels["playback.next_up_wait"],
    });
    expect(wait).toBeDisabled();
  });

  it("leaves the next-episode wait control enabled while autoplay is on", async () => {
    renderWithProvider(<ProfilePage />);

    const wait = await screen.findByRole("slider", {
      name: strings.profile.preferences.labels["playback.next_up_wait"],
    });
    expect(wait).toBeEnabled();
  });

  it("shows the persona and the admin-managed note", async () => {
    renderWithProvider(<ProfilePage />);

    expect(await screen.findByRole("heading", { name: "Alice" })).toBeInTheDocument();
    expect(screen.getByText(strings.profile.kinds.kid)).toBeInTheDocument();
    expect(screen.getByText(strings.profile.managed.kindNote)).toBeInTheDocument();
  });

  it("exposes the security section", async () => {
    renderWithProvider(<ProfilePage />);

    expect(await screen.findByText(strings.profile.password.title)).toBeInTheDocument();
    expect(await screen.findByText(strings.profile.sessions.empty)).toBeInTheDocument();
  });

  it("replays the tour by resetting the account flag and returning home", async () => {
    renderWithProvider(<ProfilePage />);

    fireEvent.click(await screen.findByRole("button", { name: strings.profile.tour.replay }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: false }));
    await waitFor(() => expect(navigateRef.current).toHaveBeenCalledWith({ to: "/" }));
  });
});
