import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { NotFoundPage } from "@/pages/errors/NotFoundPage";

// NotFoundPage's only router dependency is its back-home <Link> — render it
// as a plain anchor so the page can be tested standalone.
import type * as TanStackRouter from "@tanstack/react-router";
vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return {
    ...actual,
    Link: ({ to, children }: { to: string; children: React.ReactNode }) => <a href={to}>{children}</a>,
  };
});

describe("NotFoundPage", () => {
  it("renders the drift-away copy", () => {
    render(<NotFoundPage />);

    expect(screen.getByText("This page drifted offshore")).toBeInTheDocument();
    expect(screen.getByText("Back to home")).toBeInTheDocument();
  });
});
