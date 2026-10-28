import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { RequestDialog } from "@/features/requests/components/RequestDialog";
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
const previewMock = mocks("requests.preview.get");
const createMock = mocks("requests.list.post");
const manualMock = mocks("requests.manual.post");

type MediaRequest = components["schemas"]["MediaRequestResponse"];
type Candidate = components["schemas"]["MediaRequestCandidateResponse"];
type Preview = components["schemas"]["MediaRequestPreviewResponse"];

const candidate: Candidate = {
  provider: "tmdb",
  provider_id: "tmdb-movie-27205",
  title: "Inception",
  year: 2010,
  media_type: "movie",
};

const preview: Preview = {
  provider: "tmdb",
  provider_id: "tmdb-movie-27205",
  media_type: "movie",
  title: "Inception",
  year: 2010,
  overview: "A thief who steals corporate secrets.",
  poster_url: null,
  runtime_minutes: 148,
  release_date: "2010-07-16",
  content_rating: "PG-13",
  vote_average: 8.8,
  vote_count: 100,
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
    overview: preview.overview,
    poster_url: null,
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

function renderDialog() {
  const onClose = vi.fn();
  const onCreated = vi.fn();
  renderWithProvider(<RequestDialog onClose={onClose} onCreated={onCreated} />);
  return { onClose, onCreated };
}

beforeEach(() => {
  searchMock.mockReset();
  previewMock.mockReset();
  createMock.mockReset();
  manualMock.mockReset();
  searchMock.mockResolvedValue(apiOk([candidate]));
  previewMock.mockResolvedValue(apiOk(preview));
  createMock.mockResolvedValue(apiOk(created()));
  manualMock.mockResolvedValue(apiOk(created()));
});

describe("RequestDialog", () => {
  it("searches, previews, and submits a provider request", async () => {
    const { onCreated, onClose } = renderDialog();

    fireEvent.change(screen.getByLabelText(strings.requests.searchLabel), {
      target: { value: "Inception" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.requests.search }));

    expect(await screen.findByText("Inception")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Inception/ }));

    expect(await screen.findByText(preview.overview!)).toBeInTheDocument();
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
    expect(onClose).toHaveBeenCalled();
    expect(searchMock).toHaveBeenCalledWith({ query: "Inception", media_type: "movie" });
    expect(previewMock).toHaveBeenCalledWith({
      provider: "tmdb",
      provider_id: "tmdb-movie-27205",
      media_type: "movie",
    });
  });

  it("shows no matches without revealing the manual fallback", async () => {
    searchMock.mockResolvedValue(apiOk([]));
    renderDialog();

    fireEvent.change(screen.getByLabelText(strings.requests.searchLabel), {
      target: { value: "Unknown" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.requests.search }));

    expect(await screen.findByText(strings.requests.noResultsTitle)).toBeInTheDocument();
    expect(screen.queryByLabelText(strings.requests.manualTitle)).not.toBeInTheDocument();
  });

  it("offers the manual form when the provider is unavailable", async () => {
    searchMock.mockResolvedValue({
      data: undefined,
      error: { code: "service_unavailable", message: "no providers" },
      response: new Response(),
    });
    renderDialog();

    fireEvent.change(screen.getByLabelText(strings.requests.searchLabel), {
      target: { value: "Inception" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.requests.search }));

    expect(
      await screen.findByText(strings.requests.providerUnavailableTitle),
    ).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(strings.requests.manualTitle), {
      target: { value: "Inception" },
    });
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
