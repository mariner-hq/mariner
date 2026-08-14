import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminScanPage } from "@/pages/admin/AdminScanPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { makeLibrary } from "@/test/factories";
import { FakeEventSource } from "@/test/mocks/event-source";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: { get: vi.fn() },
      scan: { post: vi.fn(), cancel: { post: vi.fn() } },
    },
  },
}));

import { client } from "@/lib/client";

const listGetMock = vi.mocked(client.libraries.list.get);
const scanMock = vi.mocked(client.libraries.scan.post);

function renderAdminScan() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const scanRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/scan", component: AdminScanPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([scanRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/scan"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  listGetMock.mockReset();
  scanMock.mockReset();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("AdminScanPage", () => {
  it("renders the scan dashboard with its title", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    renderAdminScan();

    expect((await screen.findAllByRole("heading", { name: strings.admin.scan.title })).length).toBeGreaterThan(0);
  });

  it("disables the scan button while a background run is active (API-driven)", async () => {
    listGetMock.mockResolvedValue(
      apiOk([
        makeLibrary({
          enrichment_status: "running",
          enrichment_done: 10,
          enrichment_total: 17,
          enrichment_failed: 0,
        }),
      ]),
    );

    renderAdminScan();

    const button = await screen.findByRole("button", { name: strings.admin.scan.scanning });
    expect(button).toBeDisabled();
  });

  it("renders the server 409 message when a scan is rejected (busy backstop)", async () => {
    listGetMock.mockResolvedValue(apiOk([makeLibrary({})]));
    // A sub-second cold-mount window where the ticker is empty but the server
    // still has a pool active → the click yields the busy 409.
    scanMock.mockRejectedValue({
      code: "conflict",
      message:
        "a scan is already running for this library — enrichment/probing/trickplay still in progress",
    });

    renderAdminScan();

    const runNow = await screen.findByRole("button", { name: strings.admin.scan.runNow });
    fireEvent.click(runNow);

    await waitFor(() =>
      expect(
        screen.getByText(
          "a scan is already running for this library — enrichment/probing/trickplay still in progress",
        ),
      ).toBeInTheDocument(),
    );
  });
});
