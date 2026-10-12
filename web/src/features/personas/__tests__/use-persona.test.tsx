import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { PersonaProvider, usePersonaCapabilities } from "@/features/personas/hooks/use-persona";

function Probe() {
  const { canSeeRatingText, forcedReadingMode } = usePersonaCapabilities();
  return <span>{`rating=${canSeeRatingText} reading=${forcedReadingMode}`}</span>;
}

describe("PersonaProvider", () => {
  it("exposes the persona's capability flags", () => {
    render(
      <PersonaProvider kind="kid">
        <Probe />
      </PersonaProvider>,
    );
    expect(screen.getByText("rating=false reading=false")).toBeInTheDocument();
  });

  it("defaults to standard capabilities outside a provider", () => {
    render(<Probe />);
    expect(screen.getByText("rating=true reading=false")).toBeInTheDocument();
  });
});
