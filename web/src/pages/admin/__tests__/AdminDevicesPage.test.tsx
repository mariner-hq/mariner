import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { AdminDevicesPage } from "@/pages/admin/AdminDevicesPage";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type DeviceResponse = components["schemas"]["DeviceResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const devicesGetMock = mocks("devices.list.get");
const revokeMock = mocks("devices.revoke.post");

function device(overrides: Partial<DeviceResponse>): DeviceResponse {
  return {
    id: "d-1",
    user_id: "u-1",
    username: "ahmed",
    display_name: "Ahmed",
    kind: "web",
    label: "Chrome on macOS",
    name: null,
    platform: "macOS",
    browser: "Chrome",
    model: null,
    first_seen_at: 1_700_000_000,
    last_seen_at: 1_700_000_000,
    session_count: 2,
    active_session_count: 1,
    ...overrides,
  };
}

const DEVICES: DeviceResponse[] = [
  device({ id: "d-1", user_id: "u-1", label: "Chrome on macOS" }),
  device({
    id: "d-2",
    user_id: "u-2",
    username: "sara",
    display_name: null,
    label: "Safari on iPad",
  }),
];

function renderAdminDevices() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const devicesRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/devices", component: AdminDevicesPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([devicesRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/devices"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  devicesGetMock.mockReset();
  revokeMock.mockReset();
});

describe("AdminDevicesPage", () => {
  it("renders devices grouped by user with labels and revoke actions", async () => {
    devicesGetMock.mockResolvedValue(apiOk(DEVICES));
    renderAdminDevices();

    expect(await screen.findByRole("heading", { name: strings.admin.devices.title })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Ahmed" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "sara" })).toBeInTheDocument();
    expect(screen.getByText("Chrome on macOS")).toBeInTheDocument();
    expect(screen.getByText("Safari on iPad")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: strings.admin.devices.revoke }).length).toBeGreaterThanOrEqual(2);
  });

  it("shows the empty state when no devices exist", async () => {
    devicesGetMock.mockResolvedValue(apiOk([]));
    renderAdminDevices();

    expect(await screen.findByText(strings.admin.devices.empty)).toBeInTheDocument();
  });

  it("renders the four device table headers", async () => {
    devicesGetMock.mockResolvedValue(apiOk(DEVICES));
    renderAdminDevices();

    const headers = within(await screen.findByRole("region", { name: "Ahmed" })).getAllByRole("columnheader");
    expect(headers).toHaveLength(4);
    expect(headers[0]).toHaveTextContent(strings.admin.devices.device);
    expect(headers[1]).toHaveTextContent(strings.admin.devices.lastActive);
    expect(headers[2]).toHaveTextContent(strings.admin.devices.signedIn);
    expect(headers[3]).toHaveTextContent(strings.admin.devices.revoke);
  });

  it("confirms a revocation and calls the endpoint with the device id", async () => {
    devicesGetMock.mockResolvedValue(apiOk(DEVICES));
    revokeMock.mockResolvedValue(apiOk(undefined));
    renderAdminDevices();

    const saraSection = await screen.findByRole("region", { name: "sara" });
    fireEvent.click(within(saraSection).getByRole("button", { name: strings.admin.devices.revoke }));

    const dialog = screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle });
    expect(within(dialog).getByText(strings.admin.devices.revokeBody)).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.devices.revoke }));

    await waitFor(() => expect(revokeMock).toHaveBeenCalledWith("d-2"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("surfaces a revoke failure inside the dialog and keeps it open", async () => {
    devicesGetMock.mockResolvedValue(apiOk(DEVICES));
    revokeMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "device not found" },
      response: new Response(),
    });
    renderAdminDevices();

    const saraSection = await screen.findByRole("region", { name: "sara" });
    fireEvent.click(within(saraSection).getByRole("button", { name: strings.admin.devices.revoke }));
    fireEvent.click(within(screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle })).getByRole("button", { name: strings.admin.devices.revoke }));

    expect(await screen.findByRole("alert")).toHaveTextContent("device not found");
    expect(screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle })).toBeInTheDocument();
  });
});
