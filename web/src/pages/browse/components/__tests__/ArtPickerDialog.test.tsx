import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { ArtPickerDialog } from "../ArtPickerDialog";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makeImageVariant } from "@/test/factories";
import { strings } from "@/lib/strings";

const resolve = createClientMocks(clientRef.current!);
const imagesGetMock = resolve("items.images.get");
const selectPutMock = resolve("items.images.select.put");

function renderDialog(open = true) {
  return renderWithProvider(
    <ArtPickerDialog itemId="item-1" open={open} onClose={vi.fn()} itemTitle="Test Item" />,
  );
}

describe("ArtPickerDialog", () => {
  beforeEach(() => {
    imagesGetMock.mockReset();
    selectPutMock.mockReset();
  });

  it("does not fetch images while closed", () => {
    renderDialog(false);

    expect(imagesGetMock).not.toHaveBeenCalled();
  });

  it("renders poster and backdrop sections, ringed selected variant, and no custom-art note", async () => {
    imagesGetMock.mockResolvedValue(
      apiOk([
        makeImageVariant({ id: "p1", kind: "poster", selected: true }),
        makeImageVariant({ id: "p2", kind: "poster", selected: false }),
        makeImageVariant({ id: "b1", kind: "backdrop", selected: false }),
        makeImageVariant({ id: "b2", kind: "backdrop", selected: true }),
      ]),
    );

    renderDialog();

    expect(await screen.findByRole("heading", { name: strings.detail.artPickerPosters })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.detail.artPickerBackdrops })).toBeInTheDocument();
    // The selected variants are marked pressed; the note stays hidden.
    expect(screen.getByRole("button", { name: "Select Posters 1" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Select Posters 2" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByText(strings.detail.artPickerCustomArt)).not.toBeInTheDocument();
  });

  it("notes custom art when a user override leaves a kind without a selection", async () => {
    imagesGetMock.mockResolvedValue(apiOk([makeImageVariant({ id: "p1", kind: "poster", selected: false })]));

    renderDialog();

    expect(await screen.findByText(strings.detail.artPickerCustomArt)).toBeInTheDocument();
  });

  it("shows an empty note for a kind with no variants", async () => {
    imagesGetMock.mockResolvedValue(apiOk([makeImageVariant({ id: "p1", kind: "poster", selected: true })]));

    renderDialog();

    // No backdrops → that section's placeholder note.
    expect(await screen.findByText(strings.detail.artPickerEmpty)).toBeInTheDocument();
  });

  it("does not offer stills — only poster/backdrop overrides are persisted", async () => {
    imagesGetMock.mockResolvedValue(
      apiOk([
        makeImageVariant({ id: "p1", kind: "poster", selected: true }),
        makeImageVariant({ id: "s1", kind: "still", selected: true }),
      ]),
    );

    renderDialog();

    await screen.findByRole("heading", { name: strings.detail.artPickerPosters });
    expect(
      screen.queryByRole("heading", { name: strings.detail.artPickerStills }),
    ).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Select Stills 1" })).not.toBeInTheDocument();
  });

  it("selects a variant on click — PUTs the override and refetches the highlight", async () => {
    // First load: nothing selected. Refetches after the select (both the
    // images and the detail invalidation reach the picker's key) resolve to
    // the overridden list with p1 selected.
    imagesGetMock
      .mockResolvedValueOnce(apiOk([makeImageVariant({ id: "p1", kind: "poster", selected: false })]))
      .mockResolvedValue(apiOk([makeImageVariant({ id: "p1", kind: "poster", selected: true })]));
    selectPutMock.mockResolvedValue(apiOk(undefined));

    renderDialog();

    const option = await screen.findByRole("button", { name: "Select Posters 1" });
    fireEvent.click(option);

    // The mutation runs async — wait for the PUT, then for the refetched list
    // to move the highlight (the dialog stays open).
    await vi.waitFor(() => {
      expect(selectPutMock).toHaveBeenCalledWith("item-1", "p1");
    });
    await vi.waitFor(() => {
      expect(screen.getByRole("button", { name: "Select Posters 1" })).toHaveAttribute("aria-pressed", "true");
    });
  });
});
