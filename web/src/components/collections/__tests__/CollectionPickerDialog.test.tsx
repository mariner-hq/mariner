import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { collectionKeys } from "@/lib/query-keys";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { CollectionPickerDialog } from "@/components/collections/CollectionPickerDialog";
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
const listGetMock = mocks("collections.list.get");
const listPostMock = mocks("collections.list.post");
const itemsPostMock = mocks("collections.items.post");
const itemsDeleteMock = mocks("collections.items.deleteById.delete");

const COLLECTIONS = [
  { id: "col-1", name: "Sci-Fi", item_count: 2, contains_target: true, created_at: 1, updated_at: 1 },
  { id: "col-2", name: "Noir", item_count: 0, contains_target: false, created_at: 2, updated_at: 2 },
];

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  itemsPostMock.mockReset();
  itemsDeleteMock.mockReset();
  listGetMock.mockResolvedValue(apiOk(COLLECTIONS));
});

describe("CollectionPickerDialog", () => {
  it("keeps the existing choices and draft when a membership refresh fails", async () => {
    const { queryClient } = renderWithProvider(
      <CollectionPickerDialog open onOpenChange={() => {}} targetKind="item" targetId="item-1" />,
    );
    await screen.findByText("Sci-Fi");
    const input = screen.getByLabelText(strings.collections.nameLabel);
    fireEvent.change(input, { target: { value: "New collection" } });
    listGetMock.mockRejectedValueOnce(new Error("offline"));
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: collectionKeys.all });
    });
    expect(await screen.findByText(strings.error.retry)).toBeVisible();
    expect(screen.getByText("Sci-Fi")).toBeVisible();
    expect(input).toHaveValue("New collection");
  });

  it("retries a failed membership read without implying an empty library", async () => {
    listGetMock.mockRejectedValueOnce(new Error("offline"));
    renderWithProvider(<CollectionPickerDialog open onOpenChange={() => {}} targetKind="item" targetId="item-1" />);
    const retry = await screen.findByText(strings.error.retry);
    expect(screen.queryByText(strings.collections.emptyTitle)).toBeNull();
    fireEvent.click(retry);
    expect(await screen.findByText("Sci-Fi")).toBeVisible();
  });

  it("preserves the draft after failed creation and reports a separate membership failure", async () => {
    listPostMock.mockResolvedValueOnce({ response: new Response(null, { status: 500 }) })
      .mockResolvedValueOnce(apiOk({ id: "col-new" }));
    itemsPostMock.mockResolvedValue({ response: new Response(null, { status: 403 }) });
    renderWithProvider(
      <CollectionPickerDialog open onOpenChange={() => {}} targetKind="item" targetId="item-1" />,
    );
    const input = await screen.findByLabelText(strings.collections.nameLabel);
    fireEvent.change(input, { target: { value: "Fresh" } });
    const create = screen.getByRole("button", { name: strings.collections.createCollectionAction });
    fireEvent.click(create);
    expect(await screen.findByRole("alert")).toBeVisible();
    expect(input).toHaveValue("Fresh");
    expect(itemsPostMock).not.toHaveBeenCalled();
    fireEvent.click(create);
    await waitFor(() => expect(itemsPostMock).toHaveBeenCalledOnce());
    expect(await screen.findByRole("alert")).toBeVisible();
    expect(input).toHaveValue("");
    expect(create).toBeDisabled();
  });

  it("lists collections with membership state and toggles via the API", async () => {
    itemsPostMock.mockResolvedValue(apiOk(undefined));
    itemsDeleteMock.mockResolvedValue(apiOk(undefined));
    renderWithProvider(
      <CollectionPickerDialog open onOpenChange={() => {}} targetKind="item" targetId="item-1" />,
    );

    expect(await screen.findByText("Sci-Fi")).toBeInTheDocument();
    const removeButton = await screen.findByRole("button", { name: strings.collections.remove });
    fireEvent.click(removeButton);

    await waitFor(() => expect(itemsDeleteMock).toHaveBeenCalledWith("col-1", "item-1"));
    expect(itemsPostMock).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: strings.collections.addTo }));
    await waitFor(() =>
      expect(itemsPostMock).toHaveBeenCalledWith("col-2", { media_item_id: "item-1", show_id: undefined }),
    );
  });

  it("queries the contains probe for a show target", async () => {
    renderWithProvider(
      <CollectionPickerDialog open onOpenChange={() => {}} targetKind="show" targetId="show-1" />,
    );

    await screen.findByText("Sci-Fi");
    expect(listGetMock).toHaveBeenCalledWith({ contains_show_id: "show-1" });
  });

  it("creates a collection and adds the target to it inline", async () => {
    listPostMock.mockResolvedValue(apiOk({ id: "col-new", name: "Fresh", item_count: 0, contains_target: null, created_at: 1, updated_at: 1 }));
    itemsPostMock.mockResolvedValue(apiOk(undefined));
    renderWithProvider(
      <CollectionPickerDialog open onOpenChange={() => {}} targetKind="item" targetId="item-1" />,
    );

    const input = await screen.findByLabelText(strings.collections.nameLabel);
    fireEvent.change(input, { target: { value: "Fresh" } });
    fireEvent.click(screen.getByRole("button", { name: strings.collections.createCollectionAction }));

    await waitFor(() => expect(listPostMock).toHaveBeenCalledWith({ name: "Fresh" }));
    await waitFor(() =>
      expect(itemsPostMock).toHaveBeenCalledWith("col-new", { media_item_id: "item-1", show_id: undefined }),
    );
  });
});
