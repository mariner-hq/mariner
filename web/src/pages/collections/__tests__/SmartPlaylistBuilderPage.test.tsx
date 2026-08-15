import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { createNavigateMock } from "@/test/mocks/router";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const navigate = createNavigateMock();

// The builder only uses useNavigate — no route tree needed in the harness.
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

beforeEach(() => {
  navigate.mockReset();
  listPostMock.mockReset();
});

describe("SmartPlaylistBuilderPage", () => {
  it("renders the name field, an AND note, and a rule row", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    expect(screen.getByRole("heading", { name: strings.collections.newPlaylistTitle })).toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.nameLabel)).toBeInTheDocument();
    expect(screen.getByText(strings.collections.allRulesAnd)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.ruleField(1))).toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.ruleValue(1))).toBeInTheDocument();
    expect(screen.getByLabelText(strings.collections.sortBy)).toHaveValue("added_desc");
  });

  it("swaps the value control to a Yes/No select when the field is Watched", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    fireEvent.change(screen.getByLabelText(strings.collections.ruleField(1)), { target: { value: "watched" } });

    expect(screen.getByLabelText(strings.collections.ruleValue(1))).toHaveValue("yes");
    expect(screen.getByRole("option", { name: strings.collections.watchedYes })).toBeInTheDocument();
  });

  it("keeps save disabled until the name and every value are filled", () => {
    renderWithProvider(<SmartPlaylistBuilderPage />);

    const saveButton = screen.getByRole("button", { name: strings.collections.savePlaylist });
    expect(saveButton).toBeDisabled();

    fireEvent.change(screen.getByLabelText(strings.collections.nameLabel), { target: { value: "Sci-Fi" } });
    expect(saveButton).toBeDisabled();

    fireEvent.change(screen.getByLabelText(strings.collections.ruleValue(1)), { target: { value: "Sci-Fi, Thriller" } });
    expect(saveButton).toBeEnabled();
  });

  it("posts the typed payload and navigates to the new playlist", async () => {
    listPostMock.mockResolvedValue(apiOk({ id: "pl-1", name: "Sci-Fi", rules: [], sort_order: null, created_at: 1, updated_at: 1 }));
    renderWithProvider(<SmartPlaylistBuilderPage />);

    fireEvent.change(screen.getByLabelText(strings.collections.nameLabel), { target: { value: "Sci-Fi" } });
    fireEvent.change(screen.getByLabelText(strings.collections.ruleValue(1)), { target: { value: "Sci-Fi, Thriller" } });
    fireEvent.click(screen.getByRole("button", { name: strings.collections.savePlaylist }));

    await waitFor(() =>
      expect(listPostMock).toHaveBeenCalledWith({
        name: "Sci-Fi",
        sort_order: "added_desc",
        rules: [{ field: "genre", operator: "in", value: ["Sci-Fi", "Thriller"] }],
      }),
    );
    expect(navigate).toHaveBeenCalledWith({ to: "/smart-playlists/$id", params: { id: "pl-1" } });
  });
});
