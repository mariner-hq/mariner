import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { HomePage } from "@/pages/shell/HomePage";

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: () => ({
    data: { id: "u1", username: "alice", display_name: "Alice" },
    error: undefined,
    isLoading: false,
  }),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

// No router needed for this page's assertions — navigation is a no-op here.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => vi.fn() };
});

function renderHomePage() {
  const queryClient = new QueryClient();
  return render(
    <QueryClientProvider client={queryClient}>
      <HomePage />
    </QueryClientProvider>,
  );
}

describe("HomePage", () => {
  it("greets the signed-in user by display name", () => {
    renderHomePage();

    expect(screen.getByText("Welcome, Alice")).toBeInTheDocument();
  });

  it("renders the continue-watching and latest-additions rows", () => {
    renderHomePage();

    expect(screen.getByText("Continue watching")).toBeInTheDocument();
    expect(screen.getByText("Latest additions")).toBeInTheDocument();
    // Appears in the continue-watching and recommended rows alike.
    expect(screen.getAllByText("The Silent Void").length).toBeGreaterThan(0);
  });
});
