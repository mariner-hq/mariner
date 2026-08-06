import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { SetupWizardPage } from "./SetupWizardPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("SetupWizardPage", () => {
  it("renders the first-run setup wizard with its welcome step", () => {
    renderWithProvider(<SetupWizardPage />);
    expect(screen.getByRole("heading", { name: strings.setup.getStarted })).toBeInTheDocument();
    expect(screen.getByText(strings.setup.brand)).toBeInTheDocument();
  });
});
