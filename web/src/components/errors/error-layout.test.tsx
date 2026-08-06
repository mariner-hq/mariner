import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { ErrorLayout } from "@/components/errors/error-layout";

describe("ErrorLayout", () => {
  it("renders title, body, and children", () => {
    render(
      <ErrorLayout icon={<span />} title="Drifted offshore" body="Not found">
        <button>Go home</button>
      </ErrorLayout>,
    );
    expect(screen.getByText("Drifted offshore")).toBeInTheDocument();
    expect(screen.getByText("Not found")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Go home" })).toBeInTheDocument();
  });
});
