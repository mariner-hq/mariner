import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";
import { ApplyJourneyDialog } from "../components/ApplyJourneyDialog";
import type { PendingRow } from "../lib/media-health";

type MetadataCandidate = components["schemas"]["MetadataCandidateResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const providersMock = mocks("admin.metadata.providers.get");
const itemSearchMock = mocks("admin.metadata.search.post");
const showSearchMock = mocks("admin.shows.metadata.search.post");
const enqueueMock = mocks("enrichment.admin.list.post");

const MOVIE_ROW: PendingRow = {
  id: "movie-1",
  kind: "item",
  title: "Example Title",
  path: "/movies/Example Title (2010).mkv",
  library_id: "lib-1",
  library_name: "Movies",
  media_type: "movie",
  bucket: "missing",
  reason: null,
};
const SECOND_ROW: PendingRow = {
  id: "movie-2",
  kind: "item",
  title: "Second Title",
  path: "/movies/Second Title (1999).mkv",
  library_id: "lib-1",
  library_name: "Movies",
  media_type: "movie",
  bucket: "fallback",
  reason: null,
};
const SHOW_ROW: PendingRow = {
  id: "show-1",
  kind: "show",
  title: "Example Show",
  path: null,
  library_id: "lib-2",
  library_name: "TV",
  media_type: "tv",
  bucket: "needs_review",
  reason: "missing poster",
};

const CANDIDATE: MetadataCandidate = {
  provider_id: "tmdb-movie-123",
  title: "The Message",
  year: 1976,
  media_type: "movie",
  poster_url: "https://example.com/poster.jpg",
};

const SHOW_CANDIDATE: MetadataCandidate = {
  provider_id: "tvdb-tv-456",
  title: "Example Show",
  year: 2008,
  media_type: "tv",
  poster_url: null,
};

function renderJourney(
  targets: readonly PendingRow[],
  onQueued = vi.fn(),
  onClose = vi.fn(),
) {
  renderWithProvider(
    <ApplyJourneyDialog targets={targets} onQueued={onQueued} onClose={onClose} />,
  );
  return { onQueued, onClose };
}

beforeEach(() => {
  providersMock.mockReset();
  itemSearchMock.mockReset();
  showSearchMock.mockReset();
  enqueueMock.mockReset();
  providersMock.mockResolvedValue(
    apiOk({ names: ["TMDb", "TVDB"], defaults: { movie: "TMDb", tv: "TVDB" } }),
  );
  itemSearchMock.mockResolvedValue(apiOk([CANDIDATE]));
  showSearchMock.mockResolvedValue(apiOk([SHOW_CANDIDATE]));
  enqueueMock.mockResolvedValue(apiOk({ job_id: "job-9" }));
});

describe("ApplyJourneyDialog", () => {
  it("searches, shows thumbnails, collects a match and submits one apply job", async () => {
    const { onQueued } = renderJourney([MOVIE_ROW]);

    expect(await screen.findByText(strings.admin.healthReal.journey.title)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.healthReal.journey.step(1, 1))).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByLabelText(strings.admin.healthReal.provider)).toHaveValue("TMDb"),
    );

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));
    expect(await screen.findByAltText("The Message")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /The Message/ }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.review(1) }));

    expect(
      await screen.findByRole("button", { name: strings.admin.healthReal.journey.apply(1) }),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.edit }));
    expect(await screen.findByText(strings.admin.healthReal.journey.step(1, 1))).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.review(1) }));

    expect(enqueueMock).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.apply(1) }));

    await waitFor(() =>
      expect(enqueueMock).toHaveBeenCalledWith({
        mode: "apply",
        targets: [
          {
            kind: "item",
            id: "movie-1",
            provider: "TMDb",
            provider_id: "tmdb-movie-123",
          },
        ],
      }),
    );
    expect(onQueued).toHaveBeenCalledWith("job-9");
  });

  it("supports a partial apply after collecting one of two matches", async () => {
    renderJourney([MOVIE_ROW, SECOND_ROW]);

    await waitFor(() =>
      expect(screen.getByLabelText(strings.admin.healthReal.provider)).toHaveValue("TMDb"),
    );
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));
    await screen.findByAltText("The Message");
    fireEvent.click(screen.getByRole("button", { name: /The Message/ }));

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.next }));
    expect(await screen.findByText(strings.admin.healthReal.journey.step(2, 2))).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.review(1) }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.apply(1) }));

    await waitFor(() =>
      expect(enqueueMock).toHaveBeenCalledWith({
        mode: "apply",
        targets: [
          {
            kind: "item",
            id: "movie-1",
            provider: "TMDb",
            provider_id: "tmdb-movie-123",
          },
        ],
      }),
    );
  });

  it("asks before discarding collected matches", async () => {
    const { onClose } = renderJourney([MOVIE_ROW]);

    await waitFor(() =>
      expect(screen.getByLabelText(strings.admin.healthReal.provider)).toHaveValue("TMDb"),
    );
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));
    await screen.findByAltText("The Message");
    fireEvent.click(screen.getByRole("button", { name: /The Message/ }));

    const closeButtons = screen.getAllByRole("button", {
      name: strings.common.closeDialog,
    });
    fireEvent.click(closeButtons[closeButtons.length - 1]);

    expect(await screen.findByText(strings.admin.healthReal.journey.discardTitle)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.journey.discard }));
    expect(onClose).toHaveBeenCalled();
    expect(enqueueMock).not.toHaveBeenCalled();
  });

  it("uses the show search endpoint for a show target", async () => {
    renderJourney([SHOW_ROW]);

    await waitFor(() =>
      expect(screen.getByLabelText(strings.admin.healthReal.provider)).toHaveValue("TVDB"),
    );
    expect(screen.getByLabelText(strings.admin.healthReal.query)).toHaveValue("Example Show");

    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));
    await waitFor(() =>
      expect(showSearchMock).toHaveBeenCalledWith("show-1", {
        provider: "TVDB",
        query: "Example Show",
      }),
    );
    expect(await screen.findByText("tvdb-tv-456")).toBeInTheDocument();
  });
});
