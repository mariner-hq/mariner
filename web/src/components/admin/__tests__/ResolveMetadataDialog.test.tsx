import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { ResolveMetadataDialog, type ResolveTarget } from "../ResolveMetadataDialog";
import { strings } from "@/lib/strings";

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
const searchMock = mocks("admin.metadata.search.post");
const applyMock = mocks("admin.metadata.apply.post");
const showSearchMock = mocks("admin.shows.metadata.search.post");
const showApplyMock = mocks("admin.shows.metadata.apply.post");

const ITEM: ResolveTarget = { id: "item-1", label: "Odd.mkv", kind: "item" };
const SHOW: ResolveTarget = { id: "show-1", label: "New Show", kind: "show" };

function renderDialog(item: ResolveTarget = ITEM, onClose = vi.fn()) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <ResolveMetadataDialog item={item} onClose={onClose} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  providersMock.mockReset();
  searchMock.mockReset();
  applyMock.mockReset();
  showSearchMock.mockReset();
  showApplyMock.mockReset();
  providersMock.mockResolvedValue(
    apiOk({ names: ["TMDb", "TVDB"], defaults: { movie: "TMDb", tv: "TVDB" } }),
  );
});

describe("ResolveMetadataDialog", () => {
  it("lists the configured providers and preselects the movie default for an item", async () => {
    renderDialog();

    expect(await screen.findByText(ITEM.label)).toBeInTheDocument();
    const providerSelect = await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    // The item's media type (movie) default is preselectable — not hardcoded.
    expect(providerSelect.textContent).toContain("TMDb");
  });

  it("preselects the tv default provider when resolving a show", async () => {
    renderDialog(SHOW);

    const providerSelect = await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    expect(providerSelect.textContent).toContain("TVDB");
  });

  it("falls back to the movie default for an item with no library type", async () => {
    renderDialog({ id: "m-1", label: "Sigur.mkv", kind: "item" });

    const providerSelect = await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    expect(providerSelect.textContent).toContain("TMDb");
  });

  it("uses the movie default when the only movie default is configured", async () => {
    providersMock.mockResolvedValue(
      apiOk({ names: ["TVDb only"], defaults: { movie: "TVDb only", tv: null } }),
    );
    renderDialog();

    const providerSelect = await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    expect(providerSelect.textContent).toContain("TVDb only");
  });

  it("shows the no-providers state when none are configured", async () => {
    providersMock.mockResolvedValue(apiOk({ names: [], defaults: { movie: null, tv: null } }));

    renderDialog();
    await screen.findByText(strings.admin.healthReal.providerEmpty);

    expect(screen.queryByRole("button", { name: strings.admin.healthReal.apply })).not.toBeInTheDocument();
    expect(screen.queryByLabelText(strings.admin.healthReal.query)).not.toBeInTheDocument();
  });

  it("searches the item provider, lists candidates, and applies the selected one", async () => {
    searchMock.mockResolvedValue(
      apiOk([
        { provider_id: "27205", title: "Example Title", year: 2010, media_type: "movie", poster_url: "https://example.com/poster.jpg" },
        { provider_id: "999", title: "Example Title", year: 2002, media_type: "movie" },
      ]),
    );
    applyMock.mockResolvedValue(apiOk(undefined));

    renderDialog();
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });

    fireEvent.change(screen.getByLabelText(strings.admin.healthReal.query), {
      target: { value: "example_title" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));

    await waitFor(() => expect(searchMock).toHaveBeenCalledWith("item-1", { provider: "TMDb", query: "example_title" }));
    expect(await screen.findAllByText("Example Title")).toHaveLength(2);
    expect(await screen.findAllByText(new RegExp(strings.admin.healthReal.typeMovie))).toHaveLength(2);
    expect(await screen.findAllByRole("img", { name: "Example Title" })).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: /27205/ }));
    expect(screen.getByLabelText(strings.admin.healthReal.providerId)).toHaveValue("27205");
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.apply }));

    await waitFor(() =>
      expect(applyMock).toHaveBeenCalledWith("item-1", { provider: "TMDb", provider_id: "27205" }),
    );
    expect(await screen.findByText(strings.admin.healthReal.applied)).toBeInTheDocument();
  });

  it("routes search and apply to the show endpoints when resolving a show", async () => {
    showSearchMock.mockResolvedValue(
      apiOk([{ provider_id: "tvdb-tv-99", title: "New Show", year: 2010, media_type: "tv" }]),
    );
    showApplyMock.mockResolvedValue(apiOk(undefined));

    renderDialog(SHOW);
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });

    fireEvent.change(screen.getByLabelText(strings.admin.healthReal.query), {
      target: { value: "new show" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));

    await waitFor(() =>
      expect(showSearchMock).toHaveBeenCalledWith("show-1", { provider: "TVDB", query: "new show" }),
    );
    expect(await screen.findByRole("button", { name: /tvdb-tv-99/ })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /tvdb-tv-99/ }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.apply }));

    await waitFor(() =>
      expect(showApplyMock).toHaveBeenCalledWith("show-1", { provider: "TVDB", provider_id: "tvdb-tv-99" }),
    );
    expect(await screen.findByText(strings.admin.healthReal.applied)).toBeInTheDocument();
  });

  it("calls onApplied after a successful apply so detail pages can refresh", async () => {
    const onApplied = vi.fn();
    applyMock.mockResolvedValue(apiOk(undefined));

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={queryClient}>
        <ResolveMetadataDialog item={ITEM} onClose={vi.fn()} onApplied={onApplied} />
      </QueryClientProvider>,
    );
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });

    fireEvent.change(screen.getByLabelText(strings.admin.healthReal.providerId), {
      target: { value: "27205" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.apply }));

    await waitFor(() => expect(onApplied).toHaveBeenCalledTimes(1));
  });

  it("supports typing a provider id directly without searching", async () => {
    applyMock.mockResolvedValue(apiOk(undefined));

    renderDialog();
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });

    fireEvent.change(screen.getByLabelText(strings.admin.healthReal.providerId), {
      target: { value: "27205" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.apply }));

    await waitFor(() =>
      expect(applyMock).toHaveBeenCalledWith("item-1", { provider: "TMDb", provider_id: "27205" }),
    );
  });

  it("explains why an NFO-protected item cannot be replaced", async () => {
    const message = "Local NFO metadata owns this match. Update the NFO first.";
    applyMock.mockRejectedValue({ code: "unprocessable_entity", message });
    renderDialog();
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    fireEvent.change(screen.getByLabelText(strings.admin.healthReal.providerId), {
      target: { value: "27205" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.apply }));
    expect(await screen.findByRole("alert")).toHaveTextContent(message);
    expect(screen.queryByText(strings.admin.healthReal.applied)).not.toBeInTheDocument();
  });

  it("shows a friendly error message on provider search failure", async () => {
    searchMock.mockRejectedValue(new Error("internal server error"));

    renderDialog();
    await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });

    fireEvent.change(screen.getByLabelText(strings.admin.healthReal.query), {
      target: { value: "example_title" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.search }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(strings.admin.healthReal.searchFailedBody);
    expect(alert.textContent).not.toContain("internal server error");
  });
});
