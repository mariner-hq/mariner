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

type SessionResponse = components["schemas"]["SessionResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const sessionsGetMock = mocks("sessions.list.get");
const revokeMock = mocks("sessions.deleteById.delete");

const SESSIONS: SessionResponse[] = [
  {
    id: "tok-1",
    user_id: "u-1",
    username: "ahmed",
    display_name: "Ahmed",
    is_current: true,
    created_at: 1_700_000_000,
    expires_at: 1_900_000_000,
  },
  {
    id: "tok-2",
    user_id: "u-2",
    username: "sara",
    display_name: null,
    is_current: false,
    created_at: 1_700_000_000,
    expires_at: 1_900_000_000,
  },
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
  sessionsGetMock.mockReset();
  revokeMock.mockReset();
});

describe("AdminDevicesPage", () => {
  it("renders signed-in sessions grouped by user with revoke actions", async () => {
    sessionsGetMock.mockResolvedValue(apiOk(SESSIONS));
    renderAdminDevices();

    expect(await screen.findByRole("heading", { name: strings.admin.devices.title })).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Ahmed" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "sara" })).toBeInTheDocument();
    expect(screen.getByText("ahmed")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.devices.thisDevice)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: strings.admin.devices.revoke }).length).toBeGreaterThanOrEqual(2);
  });

  it("badges sessions whose token has expired", async () => {
    sessionsGetMock.mockResolvedValue(apiOk([{ ...SESSIONS[0], expires_at: 1_600_000_000 }]));
    renderAdminDevices();

    expect(await screen.findByText(strings.admin.devices.expired)).toBeInTheDocument();
  });

  it("shows the empty state when no sessions exist", async () => {
    sessionsGetMock.mockResolvedValue(apiOk([]));
    renderAdminDevices();

    expect(await screen.findByText(strings.admin.devices.empty)).toBeInTheDocument();
  });

  it("renders the four device table headers", async () => {
    sessionsGetMock.mockResolvedValue(apiOk(SESSIONS));
    renderAdminDevices();

    // Pin the column set — a header/value mismatch here means the table is
    // showing the wrong cells (regression guard for the devices table).
    const headers = within(await screen.findByRole("region", { name: "ahmed" })).getAllByRole("columnheader");
    expect(headers).toHaveLength(4);
    expect(headers[0]).toHaveTextContent(strings.admin.devices.device);
    expect(headers[1]).toHaveTextContent(strings.admin.devices.signedIn);
    expect(headers[2]).toHaveTextContent(strings.admin.devices.expires);
    expect(headers[3]).toHaveTextContent(strings.admin.devices.revoke);
  });

  it("confirms a revocation and calls the delete endpoint with the session id", async () => {
    sessionsGetMock.mockResolvedValue(apiOk(SESSIONS));
    revokeMock.mockResolvedValue(apiOk(undefined));
    renderAdminDevices();

    const saraSection = await screen.findByRole("region", { name: "sara" });
    fireEvent.click(within(saraSection).getByRole("button", { name: strings.admin.devices.revoke }));

    const dialog = screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle });
    expect(within(dialog).getByText(strings.admin.devices.revokeBody)).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.admin.devices.revoke }));

    await waitFor(() => expect(revokeMock).toHaveBeenCalledWith("tok-2"));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("surfaces a revoke failure inside the dialog and keeps it open", async () => {
    sessionsGetMock.mockResolvedValue(apiOk(SESSIONS));
    revokeMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "session not found" },
      response: new Response(),
    });
    renderAdminDevices();

    const saraSection = await screen.findByRole("region", { name: "sara" });
    fireEvent.click(within(saraSection).getByRole("button", { name: strings.admin.devices.revoke }));
    fireEvent.click(within(screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle })).getByRole("button", { name: strings.admin.devices.revoke }));

    expect(await screen.findByRole("alert")).toHaveTextContent("session not found");
    expect(screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle })).toBeInTheDocument();
  });

  it("redirects to /login after revoking the current session", async () => {
    sessionsGetMock.mockResolvedValue(apiOk(SESSIONS));
    revokeMock.mockResolvedValue(apiOk(undefined));

    // jsdom's Location is non-redefinable — swap the whole object and observe
    // the page's `window.location.href = "/login"` assignment (same pattern
    // as the login redirect test).
    let locationHref = window.location.href;
    const originalLocation = window.location;
    Object.defineProperty(window, "location", {
      configurable: true,
      value: {
        get href() {
          return locationHref;
        },
        set href(value: string) {
          locationHref = value;
        },
      },
    });
    try {
      renderAdminDevices();

      // Ahmed's session is_current — revoking it must sign the admin out.
      const ahmedSection = await screen.findByRole("region", { name: "ahmed" });
      fireEvent.click(within(ahmedSection).getByRole("button", { name: strings.admin.devices.revoke }));
      fireEvent.click(within(screen.getByRole("dialog", { name: strings.admin.devices.revokeTitle })).getByRole("button", { name: strings.admin.devices.revoke }));

      await waitFor(() => expect(revokeMock).toHaveBeenCalledWith("tok-1"));
      await waitFor(() => expect(locationHref).toBe("/login"));
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });
});
