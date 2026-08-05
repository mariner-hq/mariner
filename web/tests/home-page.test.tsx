import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { HomePage } from "../src/routes/HomePage";

vi.mock("../src/hooks/use-auth", () => ({
  useCurrentUser: () => ({
    data: { id: "u1", username: "alice", display_name: "Alice" },
    error: undefined,
    isLoading: false,
  }),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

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
    expect(screen.getByText("Your library will appear here.")).toBeInTheDocument();
  });

  it("offers a sign-out button", () => {
    renderHomePage();

    expect(screen.getByRole("button", { name: "Sign out" })).toBeInTheDocument();
  });
});
