import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

const mutate = vi.fn();

const devices = [
  {
    id: "d-1",
    user_id: "u-1",
    kind: "web",
    label: "Chrome on macOS",
    name: "Laptop",
    platform: "macOS",
    browser: "Chrome",
    model: null,
    first_seen_at: 1,
    last_seen_at: 1_700_000_000,
    session_count: 2,
    active_session_count: 1,
  },
  {
    id: "d-2",
    user_id: "u-1",
    kind: "web",
    label: "Safari on iPad",
    name: null,
    platform: "iPad",
    browser: "Safari",
    model: "iPad",
    first_seen_at: 1,
    last_seen_at: 1_700_000_000,
    session_count: 1,
    active_session_count: 1,
  },
];

vi.mock("@/features/profile/hooks/use-devices", () => ({
  useOwnDevices: () => ({ data: devices, isLoading: false, isError: false }),
  useRenameDevice: () => ({ mutate, isPending: false, isError: false }),
  useRevokeDevice: () => ({ mutate, isPending: false, isError: false }),
  useMergeDevice: () => ({ mutate, isPending: false, isError: false }),
}));

import { DeviceList } from "../DeviceList";

beforeEach(() => mutate.mockReset());

describe("DeviceList", () => {
  it("renders one entry per device with its label and session count", () => {
    renderWithProvider(<DeviceList />);

    expect(screen.getAllByText("Laptop").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Safari on iPad").length).toBeGreaterThan(0);
    expect(screen.getAllByText(/1 session/).length).toBeGreaterThan(0);
  });

  it("revokes a device and starts a rename", () => {
    renderWithProvider(<DeviceList />);

    const revokeButtons = screen.getAllByRole("button", { name: strings.profile.devices.revoke });
    fireEvent.click(revokeButtons[0]);
    expect(mutate).toHaveBeenCalledWith("d-1");

    const renameButtons = screen.getAllByRole("button", { name: strings.profile.devices.rename });
    fireEvent.click(renameButtons[0]);
    expect(screen.getAllByRole("textbox").length).toBeGreaterThan(0);
  });
});
