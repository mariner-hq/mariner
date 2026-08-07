import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { CastDialog } from "@/pages/player/cast-dialog";
import { mockPlayer } from "@/lib/mock";
import { strings } from "@/lib/strings";

describe("CastDialog", () => {
  it("renders the cast picker with available devices", () => {
    render(
      <CastDialog
        open
        onOpenChange={vi.fn()}
        devices={mockPlayer.devices}
        activeDeviceId="dev-browser"
        onSelect={vi.fn()}
        onSelectBrowser={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: strings.player.castTitle })).toBeInTheDocument();
    expect(screen.getByText("Living Room TV")).toBeInTheDocument();
  });
});
