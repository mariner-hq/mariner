import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { ResolveMetadataDialog } from "../ResolveMetadataDialog";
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

const ITEM = { id: "item-1", label: "Odd.mkv" };

function renderDialog(onClose = vi.fn()) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <ResolveMetadataDialog item={ITEM} onClose={onClose} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  providersMock.mockReset();
  searchMock.mockReset();
  applyMock.mockReset();
  providersMock.mockResolvedValue(apiOk({ names: ["TMDb", "TVDB"] }));
});

describe("ResolveMetadataDialog", () => {
  it("lists the configured providers and shows the item label", async () => {
    renderDialog();

    expect(await screen.findByText(ITEM.label)).toBeInTheDocument();
    const providerSelect = await screen.findByRole("combobox", { name: strings.admin.healthReal.provider });
    // The first provider is preselected.
    expect(providerSelect.textContent).toContain("TMDb");
  });

  it("shows the no-providers state when none are configured", async () => {
    providersMock.mockResolvedValue(apiOk({ names: [] }));

    renderDialog();
    await screen.findByText(strings.admin.healthReal.providerEmpty);

    expect(screen.queryByRole("button", { name: strings.admin.healthReal.apply })).not.toBeInTheDocument();
    // The query/id inputs are hidden too — nothing to resolve against.
    expect(screen.queryByLabelText(strings.admin.healthReal.query)).not.toBeInTheDocument();
  });

  it("searches the provider, lists candidates, and applies the selected one", async () => {
    searchMock.mockResolvedValue(
      apiOk([
        { provider_id: "27205", title: "Example Title", year: 2010, media_type: "movie" },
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

    // Picking a candidate fills the provider-id field; apply persists it.
    fireEvent.click(screen.getByRole("button", { name: /27205/ }));
    expect(screen.getByLabelText(strings.admin.healthReal.providerId)).toHaveValue("27205");
    fireEvent.click(screen.getByRole("button", { name: strings.admin.healthReal.apply }));

    await waitFor(() =>
      expect(applyMock).toHaveBeenCalledWith("item-1", { provider: "TMDb", provider_id: "27205" }),
    );
    expect(await screen.findByText(strings.admin.healthReal.applied)).toBeInTheDocument();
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
});
