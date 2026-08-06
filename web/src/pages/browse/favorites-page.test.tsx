import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { FavoritesPage } from "@/pages/browse/FavoritesPage";
import { renderWithProvider } from "@/test/render-page";

// No router needed: navigation is a no-op for these assertions.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => () => {} };
});

describe("FavoritesPage", () => {
  it("renders the favorited items", () => {
    renderWithProvider(<FavoritesPage />);

    expect(screen.getByText("Favorites")).toBeInTheDocument();
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("True North")).toBeInTheDocument();
    expect(screen.getByText("Deep Field")).toBeInTheDocument();
  });
});
