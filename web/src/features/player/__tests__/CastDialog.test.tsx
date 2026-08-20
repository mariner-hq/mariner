import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { CastDialog } from "@/features/player/components/CastDialog";
import { strings } from "@/lib/strings";

describe("CastDialog", () => {
  it("renders the cast picker with available devices", () => {
    render(
      <CastDialog
        open
        onOpenChange={vi.fn()}
        devices={[
          { id: "dev-browser", name: "This Browser", kind: "browser", status: "playing" },
          { id: "dev-tv", name: "Living Room TV", kind: "tv", status: "ready" },
        ]}
        activeDeviceId="dev-browser"
        onSelect={vi.fn()}
        onSelectBrowser={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: strings.player.castTitle })).toBeInTheDocument();
    expect(screen.getByText("Living Room TV")).toBeInTheDocument();
  });

  it("shows a device as playing when its status says so, even if it is not the selection", () => {
    render(
      <CastDialog
        open
        onOpenChange={vi.fn()}
        devices={[
          { id: "dev-tv", name: "Living Room TV", kind: "tv", status: "playing" },
          { id: "dev-bedroom", name: "Bedroom Chromecast", kind: "tv", status: "ready" },
        ]}
        activeDeviceId="dev-bedroom"
        onSelect={vi.fn()}
        onSelectBrowser={vi.fn()}
      />,
    );

    // Living Room TV is streaming on another client — badge from status, not selection.
    expect(screen.getByRole("button", { name: /Living Room TV/ })).toHaveTextContent(strings.player.playing);
    // The selected-but-ready device is this session's target — still "playing".
    expect(screen.getByRole("button", { name: /Bedroom Chromecast/ })).toHaveTextContent(strings.player.playing);
  });

  it("marks ready devices as ready to cast", () => {
    render(
      <CastDialog
        open
        onOpenChange={vi.fn()}
        devices={[{ id: "dev-tv", name: "Living Room TV", kind: "tv", status: "ready" }]}
        activeDeviceId="dev-browser"
        onSelect={vi.fn()}
        onSelectBrowser={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: /Living Room TV/ })).toHaveTextContent(strings.player.readyToCast);
  });
});
