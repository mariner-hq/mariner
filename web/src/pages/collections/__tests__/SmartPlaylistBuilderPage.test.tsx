import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { createNavigateMock } from "@/test/mocks/router";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const navigate = createNavigateMock();

// The builder only uses useNavigate, so no route tree is needed in the harness.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigate };
});

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { SmartPlaylistBuilderPage } from "../SmartPlaylistBuilderPage";

const mocks = createClientMocks(clientRef.current!);
const listPostMock = mocks("smart_playlists.list.post");
const updatePutMock = mocks("smart_playlists.update.put");
const browseMock = mocks("browse.list.post");
const genresMock = mocks("genres.list.get");

const GENRE = { id: "g-1", name: "Sci-Fi", item_count: 3, image_url: null, created_at: 1, updated_at: 1 };

beforeEach(() => {
  navigate.mockReset();
  listPostMock.mockReset();
  updatePutMock.mockReset();
  browseMock.mockReset();
  genresMock.mockReset();
  genresMock.mockResolvedValue(apiOk([GENRE]));
  browseMock.mockResolvedValue(apiOk({ items: [], total: 3, offset: 0, limit: 1 }));
});

describe("SmartPlaylistBuilderPage", () => {
  it("renders the name field, a match mode toggle, and a rule row", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    expect(screen.getByRole("heading", { name: strings.collections.newPlaylistTitle })).toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.nameLabel)).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: strings.collections.matchAll }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByLabelText(strings.collections.ruleField(1))).toBeInTheDocument();
  });

  it("shows the live match count from the preview", async () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    expect(await screen.findByText(strings.collections.preview(3))).toBeInTheDocument();
  });

  it("swaps the value control for the watched field", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    fireEvent.change(screen.getByLabelText(strings.collections.ruleField(1)), {
      target: { value: "watched" },
    });

    expect(screen.getByRole("button", { name: strings.collections.watchedNo })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  it("edits one rule at a time when a group holds several of the same field", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    // Two rules in one group — the second must not become a twin of the first.
    fireEvent.click(screen.getByRole("button", { name: strings.collections.addRule }));
    expect(screen.getByLabelText(strings.collections.ruleField(1))).toHaveValue("genre");
    expect(screen.getByLabelText(strings.collections.ruleField(2))).toHaveValue("genre");

    fireEvent.change(screen.getByLabelText(strings.collections.ruleField(1)), {
      target: { value: "watched" },
    });

    expect(screen.getByLabelText(strings.collections.ruleField(1))).toHaveValue("watched");
    expect(screen.getByLabelText(strings.collections.ruleField(2))).toHaveValue("genre");

    fireEvent.click(screen.getByRole("button", { name: strings.collections.removeRule(1) }));
    expect(screen.queryByLabelText(strings.collections.ruleField(2))).not.toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.ruleField(1))).toHaveValue("genre");
  });

  it("offers only the meaningful criterion for a field", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    fireEvent.change(screen.getByLabelText(strings.collections.ruleField(1)), {
      target: { value: "year" },
    });

    const operator = screen.getByLabelText(strings.collections.ruleOperator(1));
    expect(
      within(operator)
        .getAllByRole("option")
        .map((option) => option.textContent),
    ).toEqual([
      strings.collections.operatorLabels.gte,
      strings.collections.operatorLabels.lte,
    ]);

    fireEvent.change(screen.getByLabelText(strings.collections.ruleField(1)), {
      target: { value: "title" },
    });
    expect(screen.queryByLabelText(strings.collections.ruleOperator(1))).not.toBeInTheDocument();
  });

  it("keeps save disabled until the name is filled", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    const saveButton = screen.getByRole("button", { name: strings.collections.savePlaylist });
    expect(saveButton).toBeDisabled();

    fireEvent.change(screen.getByLabelText(strings.collections.nameLabel), { target: { value: "Sci-Fi" } });
    expect(saveButton).toBeEnabled();
  });

  it("posts the compiled filter node and navigates to the new playlist", async () => {
    listPostMock.mockResolvedValue(
      apiOk({ id: "pl-1", name: "Sci-Fi", rules: null, sorts: null, created_at: 1, updated_at: 1 }),
    );
    renderWithProvider(<SmartPlaylistBuilderPage />);

    fireEvent.change(screen.getByLabelText(strings.collections.nameLabel), { target: { value: "Sci-Fi" } });
    fireEvent.click(await screen.findByRole("button", { name: "Sci-Fi" }));
    fireEvent.click(screen.getByRole("button", { name: strings.collections.savePlaylist }));

    await waitFor(() => expect(listPostMock).toHaveBeenCalled());
    const body = listPostMock.mock.calls[0][0] as { name: string; sorts: string[]; rules: unknown };
    expect(body.name).toBe("Sci-Fi");
    expect(body.sorts).toEqual(["added_desc"]);
    expect(body.rules).toEqual({
      kind: "group",
      conjunction: "and",
      children: [
        {
          kind: "group",
          conjunction: "and",
          children: [
            {
              kind: "clause",
              field: "genre",
              operator: "in",
              value: { type: "text_list", value: ["g-1"] },
            },
          ],
        },
      ],
    });
    expect(navigate).toHaveBeenCalledWith(
      expect.objectContaining({ to: "/smart-playlists/$id", params: { id: "pl-1" } }),
    );
  });

  it("hydrates an existing playlist and PUTs the edited definition", async () => {
    updatePutMock.mockResolvedValue(
      apiOk({ id: "pl-9", name: "Renamed", rules: null, sorts: null, created_at: 1, updated_at: 2 }),
    );
    const playlist = {
      id: "pl-9",
      name: "Weekend Sci-Fi",
      rules: {
        kind: "group",
        conjunction: "and",
        children: [
          {
            kind: "group",
            conjunction: "and",
            children: [
              { kind: "clause", field: "watched", operator: "eq", value: { type: "bool", value: true } },
            ],
          },
        ],
      },
      sorts: "rating_desc",
      created_at: 1,
      updated_at: 2,
    };
    renderWithProvider(<SmartPlaylistBuilderPage playlist={playlist} />);

    expect(
      screen.getByRole("heading", { name: strings.collections.editPlaylistTitle }),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.nameLabel)).toHaveValue("Weekend Sci-Fi");
    expect(screen.getByLabelText(strings.collections.ruleField(1))).toHaveValue("watched");

    fireEvent.change(screen.getByLabelText(strings.collections.nameLabel), {
      target: { value: "Renamed" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.collections.savePlaylist }));

    await waitFor(() => expect(updatePutMock).toHaveBeenCalled());
    const [id, body] = updatePutMock.mock.calls[0] as unknown as [string, { name: string; sorts: string[] }];
    expect(id).toBe("pl-9");
    expect(body.name).toBe("Renamed");
    expect(navigate).toHaveBeenCalledWith(
      expect.objectContaining({ to: "/smart-playlists/$id", params: { id: "pl-9" } }),
    );
  });

  it("preserves the engine default sort when editing a playlist with no stored sort", async () => {
    updatePutMock.mockResolvedValue(
      apiOk({ id: "pl-2", name: "Cozy", rules: null, sorts: null, created_at: 1, updated_at: 2 }),
    );
    const playlist = {
      id: "pl-2",
      name: "Cozy",
      rules: { kind: "group", conjunction: "and", children: [] },
      sorts: null,
      created_at: 1,
      updated_at: 2,
    };
    renderWithProvider(<SmartPlaylistBuilderPage playlist={playlist} />);

    // A stored null means title ascending; the builder must not silently switch
    // the playlist to "date added" on an untouched save.
    expect(screen.getByRole("button", { name: strings.library.sortBy })).toHaveTextContent(
      strings.library.title,
    );

    fireEvent.click(screen.getByRole("button", { name: strings.collections.savePlaylist }));
    await waitFor(() => expect(updatePutMock).toHaveBeenCalled());
    const [, body] = updatePutMock.mock.calls[0] as unknown as [string, { sorts: string[] }];
    expect(body.sorts).toEqual(["title_asc"]);
  });
});
