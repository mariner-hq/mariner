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

import { MetadataEditDialog } from "../MetadataEditDialog";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type MetadataDetailResponse = components["schemas"]["MetadataDetailResponse"];

const resolve = createClientMocks(clientRef.current!);
const metadataGetMock = resolve("metadata.items.metadata.get");
const metadataPutMock = resolve("metadata.items.metadata.put");
const metadataDeleteMock = resolve("metadata.items.metadata.delete");

const DETAIL: MetadataDetailResponse = {
  provider: {
    id: "meta-1",
    media_item_id: "item-1",
    title: "Provider Title",
    year: 2001,
    runtime: 120,
    overview: "Provider overview",
    needs_review: false,
    created_at: 1,
    updated_at: 1,
  },
  overrides: [{ field_name: "title", override_value: "Custom Title", updated_at: 2 }],
};

function renderDialog(open = true) {
  return renderWithProvider(
    <MetadataEditDialog itemId="item-1" open={open} onClose={vi.fn()} itemTitle="Test Item" />,
  );
}

describe("MetadataEditDialog", () => {
  beforeEach(() => {
    metadataGetMock.mockReset();
    metadataPutMock.mockReset();
    metadataDeleteMock.mockReset();
  });

  it("does not fetch metadata while closed", () => {
    renderDialog(false);

    expect(metadataGetMock).not.toHaveBeenCalled();
  });

  it("renders overrides over the provider baseline", async () => {
    metadataGetMock.mockResolvedValue(apiOk(DETAIL));

    renderDialog();

    expect(await screen.findByLabelText(strings.detail.editTitle)).toHaveValue("Custom Title");
    expect(screen.getByLabelText(strings.detail.editYear)).toHaveValue("2001");
    expect(screen.getByText(strings.detail.customized)).toBeInTheDocument();
  });

  it("saves a changed field through a per-field override", async () => {
    metadataGetMock.mockResolvedValue(apiOk(DETAIL));
    metadataPutMock.mockResolvedValue(
      apiOk({ field_name: "title", override_value: "New Title", updated_at: 3 }),
    );

    renderDialog();

    const title = await screen.findByLabelText(strings.detail.editTitle);
    fireEvent.change(title, { target: { value: "New Title" } });
    fireEvent.click(
      screen.getByRole("button", {
        name: `${strings.detail.save} ${strings.detail.editTitle}`,
      }),
    );

    await vi.waitFor(() => {
      expect(metadataPutMock).toHaveBeenCalledWith("item-1", {
        field_name: "title",
        value: "New Title",
      });
    });
  });

  it("clears an overridden field", async () => {
    metadataGetMock.mockResolvedValue(apiOk(DETAIL));
    metadataDeleteMock.mockResolvedValue(apiOk(undefined));

    renderDialog();

    fireEvent.click(
      await screen.findByRole("button", {
        name: `${strings.detail.clear} ${strings.detail.editTitle}`,
      }),
    );

    await vi.waitFor(() => {
      expect(metadataDeleteMock).toHaveBeenCalledWith("item-1", { field_name: "title" });
    });
  });
});
