import { beforeEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { ExploreTab } from "@/features/requests/components/ExploreTab";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const mocks = createClientMocks(clientRef.current!);
const searchMock = mocks("requests.search.get");
const createMock = mocks("requests.list.post");
const manualMock = mocks("requests.manual.post");

type Candidate = components["schemas"]["MediaRequestCandidateResponse"];
type MediaRequest = components["schemas"]["MediaRequestResponse"];

const candidate: Candidate = {
  provider: "tmdb",
  provider_id: "tmdb-movie-27205",
  title: "Inception",
  year: 2010,
  media_type: "movie",
  overview: "A thief who steals corporate secrets through dream-sharing.",
  poster_url: "https://image.example/inception.jpg",
  in_library: true,
};

function created(): MediaRequest {
  return {
    id: "req-1",
    source: "provider",
    title: "Inception",
    year: 2010,
    description: null,
    provider: "tmdb",
    provider_id: "tmdb-movie-27205",
    media_type: "movie",
    overview: candidate.overview,
    poster_url: candidate.poster_url,
    runtime_minutes: 148,
    release_date: "2010-07-16",
    content_rating: "PG-13",
    vote_average: 8.8,
    vote_count: 100,
    note: "please",
    status: "pending",
    created_at: 1,
    updated_at: 1,
    resolved_at: null,
  };
}

/** URL-owned state is controlled by the page; the test harness owns it. */
function Harness({ onCreated }: { onCreated: (request: MediaRequest) => void }) {
  const [mediaType, setMediaType] = useState<"all" | "movie" | "tv">("all");
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  return (
    <ExploreTab
      mediaType={mediaType}
      submittedQuery={query}
      page={page}
      onMediaTypeChange={(next) => {
        setMediaType(next);
        setQuery("");
        setPage(0);
      }}
      onSubmit={(next) => {
        setQuery(next);
        setPage(0);
      }}
      onClear={() => {
        setQuery("");
        setPage(0);
      }}
      onPageChange={setPage}
      onCreated={onCreated}
    />
  );
}

function renderExplore() {
  const onCreated = vi.fn();
  renderWithProvider(<Harness onCreated={onCreated} />);
  return { onCreated };
}

function search(query: string) {
  fireEvent.change(screen.getByLabelText(strings.requests.searchLabel), {
    target: { value: query },
  });
  fireEvent.click(screen.getByRole("button", { name: strings.requests.search }));
}

beforeEach(() => {
  searchMock.mockReset();
  createMock.mockReset();
  manualMock.mockReset();
  searchMock.mockResolvedValue(apiOk([candidate]));
  createMock.mockResolvedValue(apiOk(created()));
  manualMock.mockResolvedValue(apiOk(created()));
});

describe("ExploreTab", () => {
  it("shows rich results and submits a request without a preview fetch", async () => {
    const { onCreated } = renderExplore();
    search("Inception");

    expect(await screen.findByText("Inception")).toBeInTheDocument();
    expect(
      screen.getByText("A thief who steals corporate secrets through dream-sharing."),
    ).toBeInTheDocument();
    expect(screen.getByText(strings.requests.inLibrary)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.requests.requestTitle("Inception") }));
    await screen.findByRole("dialog");
    fireEvent.change(screen.getByLabelText(strings.requests.note), {
      target: { value: "please" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.requests.send }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({
        provider: "tmdb",
        provider_id: "tmdb-movie-27205",
        media_type: "movie",
        note: "please",
      }),
    );
    expect(onCreated).toHaveBeenCalled();
  });

  it("pages a fixed-size result set", async () => {
    searchMock.mockResolvedValue(
      apiOk(
        Array.from({ length: 13 }, (_, index) => ({
          ...candidate,
          provider_id: `tmdb-movie-${index}`,
          title: `Title ${index + 1}`,
        })),
      ),
    );
    renderExplore();
    search("Title");

    expect(await screen.findByText("Title 1")).toBeInTheDocument();
    expect(screen.queryByText("Title 13")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.common.pagination.next }));
    expect(await screen.findByText("Title 13")).toBeInTheDocument();
    expect(screen.queryByText("Title 1")).not.toBeInTheDocument();
  });

  it("does not dismiss the composer while the create is in flight", async () => {
    createMock.mockReturnValue(new Promise(() => {}));
    renderExplore();
    search("Inception");

    fireEvent.click(
      await screen.findByRole("button", {
        name: strings.requests.requestTitle("Inception"),
      }),
    );
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: strings.requests.send }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: strings.requests.sending }),
      ).toBeDisabled(),
    );

    const closeButtons = screen.getAllByRole("button", {
      name: strings.common.closeDialog,
    });
    fireEvent.click(closeButtons[closeButtons.length - 1]);

    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("clears the active results when the search input is cleared", async () => {
    renderExplore();
    search("Inception");
    expect(await screen.findByText("Inception")).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText(strings.requests.searchLabel), {
      target: { value: "" },
    });

    expect(screen.queryByText("Inception")).not.toBeInTheDocument();
    expect(screen.getByText(strings.requests.exploreIntroTitle)).toBeInTheDocument();
  });

  it("shows no matches without the manual form", async () => {
    searchMock.mockResolvedValue(apiOk([]));
    renderExplore();
    search("Unknown");

    expect(await screen.findByText(strings.requests.noResultsTitle)).toBeInTheDocument();
    expect(screen.queryByLabelText(strings.requests.manualTitle)).not.toBeInTheDocument();
  });

  it("falls back to a manual request when submit reports providers unavailable", async () => {
    createMock.mockResolvedValue({
      data: undefined,
      error: { code: "service_unavailable", message: "no providers" },
      response: new Response(),
    });
    renderExplore();
    search("Inception");

    fireEvent.click(
      await screen.findByRole("button", {
        name: strings.requests.requestTitle("Inception"),
      }),
    );
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: strings.requests.send }));
    expect(
      await within(dialog).findByText(strings.requests.providerUnavailableTitle),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(strings.requests.manualTitle)).toHaveValue("Inception");

    fireEvent.change(screen.getByLabelText(strings.requests.manualDescription), {
      target: { value: "2010, Nolan" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.requests.sendManual }));

    await waitFor(() =>
      expect(manualMock).toHaveBeenCalledWith({
        title: "Inception",
        description: "2010, Nolan",
      }),
    );
  });

  it("offers the manual fallback when providers are unavailable", async () => {
    searchMock.mockResolvedValue({
      data: undefined,
      error: { code: "service_unavailable", message: "no providers" },
      response: new Response(),
    });
    renderExplore();
    search("Inception");

    expect(
      await screen.findByText(strings.requests.providerUnavailableTitle),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(strings.requests.manualTitle)).toHaveValue("Inception");
    fireEvent.change(screen.getByLabelText(strings.requests.manualDescription), {
      target: { value: "2010, Nolan" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.requests.sendManual }));

    await waitFor(() =>
      expect(manualMock).toHaveBeenCalledWith({
        title: "Inception",
        description: "2010, Nolan",
      }),
    );
  });
});
