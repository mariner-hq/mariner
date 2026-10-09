import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";

import { authSession } from "@/test/mocks/auth";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeItem, makeLibrary, makeMovieEntry } from "@/test/factories";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import type * as TanStackRouter from "@tanstack/react-router";

const { navigateRef } = vi.hoisted(() => ({ navigateRef: { current: vi.fn() } }));

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigateRef.current };
});

vi.mock("@/features/player/lib/playback-launch", () => ({
  setPlaybackLaunch: vi.fn(),
}));

import { HomePage } from "@/pages/shell/HomePage";
import { useCurrentUser } from "@/hooks/use-auth";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";

const mocks = createClientMocks(clientRef.current!);
const homeGetMock = mocks("home.list.get");
const prefsGet = mocks("me.preferences.get");
const prefPut = mocks("me.preferences.update.put");

const LIBRARY = makeLibrary({ name: "Movies", item_count: 1 });

function renderHomePage() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <HomePage />
    </QueryClientProvider>,
  );
}

function seedContent() {
  homeGetMock.mockResolvedValue(
    apiOk({
      libraries: [LIBRARY],
      featured: [
        makeMovieEntry({
          title: "The Silent Void",
          updated_at: 20,
          poster_url: "https://art.example/poster.jpg",
          backdrop_url: "https://art.example/backdrop.jpg",
        }),
      ],
      continue_watching: [makeItem({ id: "i1", title: "The Silent Void", updated_at: 20 })],
      favorites: [],
      recently_added: [],
    }),
  );
}

function seedCompleted(completed: boolean) {
  prefsGet.mockResolvedValue(
    apiOk({
      preferences: [
        {
          key: TOUR_COMPLETION_KEY,
          value: completed,
          source: "profile",
          kind: "bool",
          section: "onboarding",
          hidden: true,
        },
      ],
    }),
  );
}

beforeEach(() => {
  homeGetMock.mockReset();
  prefsGet.mockReset();
  prefPut.mockReset();
  navigateRef.current.mockReset();
  prefPut.mockResolvedValue(apiOk({ key: TOUR_COMPLETION_KEY, value: true, source: "profile", applied: true }));
  vi.mocked(useCurrentUser).mockReturnValue(authSession({ username: "alice", display_name: "Alice" }) as never);
});

describe("HomePage onboarding tour", () => {
  it("shows the tour on a fresh account with content", async () => {
    seedContent();
    seedCompleted(false);

    renderHomePage();

    expect(await screen.findByText(strings.tour.steps.welcome.body)).toBeInTheDocument();
  });

  it("does not show the tour once the account has completed it", async () => {
    seedContent();
    seedCompleted(true);

    renderHomePage();

    // Wait for both queries to settle before asserting absence.
    expect(await screen.findByText("Featured")).toBeInTheDocument();
    await waitFor(() => expect(prefsGet).toHaveBeenCalled());
    expect(screen.queryByText(strings.tour.steps.welcome.body)).not.toBeInTheDocument();
  });

  it("persists completion when the tour is skipped", async () => {
    seedContent();
    seedCompleted(false);

    renderHomePage();
    await screen.findByText(strings.tour.steps.welcome.body);

    fireEvent.click(screen.getByRole("button", { name: strings.tour.skip }));

    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(TOUR_COMPLETION_KEY, { value: true }));
  });

  it("shows the tour on an empty library (self-contained walkthrough)", async () => {
    // No libraries at all: HomePage renders the empty state, and the mock-UI
    // tour still runs because it no longer depends on live content.
    homeGetMock.mockResolvedValue(
      apiOk({ libraries: [], featured: [], continue_watching: [], favorites: [], recently_added: [] }),
    );
    seedCompleted(false);

    renderHomePage();

    expect(await screen.findByText(strings.tour.steps.welcome.body)).toBeInTheDocument();
    expect(screen.getByText(strings.home.emptyTitle)).toBeInTheDocument();
  });
});
