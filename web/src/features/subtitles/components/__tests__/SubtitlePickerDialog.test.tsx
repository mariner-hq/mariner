import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { SubtitlePickerDialog } from "@/features/subtitles/components/SubtitlePickerDialog";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);
const listMock = mocks("subtitles.items.subtitles.get");
const searchMock = mocks("subtitles.items.subtitles.search.get");

const TRACK = {
  id: "t1",
  media_item_id: "i1",
  language: "en",
  title: null,
  format: "srt",
  source: "external",
  servable: true,
  forced: false,
  is_default: true,
  hearing_impaired: false,
  track_index: null,
  created_at: 0,
  updated_at: 0,
};

describe("SubtitlePickerDialog", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("lists the item's available tracks", async () => {
    listMock.mockResolvedValue(apiOk([TRACK]));
    renderWithProvider(
      <SubtitlePickerDialog itemId="i1" itemTitle="Movie" open onClose={() => {}} />,
    );
    expect(await screen.findByText("English")).toBeInTheDocument();
  });

  it("shows the subtitle provider credit required at the point of search", async () => {
    listMock.mockResolvedValue(apiOk([]));
    renderWithProvider(
      <SubtitlePickerDialog itemId="i1" itemTitle="Movie" open onClose={() => {}} />,
    );

    const credit = await screen.findByRole("link", {
      name: strings.about.opensubtitles.linkLabel,
    });
    expect(credit).toHaveAttribute("href", strings.about.opensubtitles.link);
    expect(screen.getByText(strings.about.opensubtitles.creditPrefix)).toBeInTheDocument();
  });

  it("shows an honest message when the provider search finds nothing", async () => {
    listMock.mockResolvedValue(apiOk([]));
    searchMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "no subtitles found" },
      response: new Response(null, { status: 404 }),
    });
    renderWithProvider(
      <SubtitlePickerDialog itemId="i1" itemTitle="Movie" open onClose={() => {}} />,
    );
    fireEvent.click(await screen.findByRole("button", { name: /Find subtitles online/i }));
    expect(
      await screen.findByText("No subtitles were found for this title."),
    ).toBeInTheDocument();
  });
});
