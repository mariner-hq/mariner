import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { RegisterPage } from "./RegisterPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("RegisterPage", () => {
  it("renders the registration form with its title", () => {
    renderWithProvider(<RegisterPage />);
    expect(screen.getByRole("heading", { name: strings.auth.registerTitle })).toBeInTheDocument();
  });
});
