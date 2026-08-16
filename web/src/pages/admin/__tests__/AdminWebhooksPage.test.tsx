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
import { AdminWebhooksPage } from "@/pages/admin/AdminWebhooksPage";
import { eventLabel } from "@/lib/events";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type WebhookConfigResponse = components["schemas"]["WebhookConfigResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("webhooks.list.get");
const listPostMock = mocks("webhooks.list.post");
const deleteMock = mocks("webhooks.deleteById.delete");
const testMock = mocks("webhooks.test.post");

const WEBHOOK: WebhookConfigResponse = {
  id: "wh-1",
  url: "https://hooks.example.com/mariner",
  event_types: ["library.scanned", "stream.started"],
  created_by: "admin",
  created_at: 1_700_000_000,
  enabled: true,
};

const NEW_WEBHOOK: WebhookConfigResponse = {
  id: "wh-2",
  url: "https://hooks.example.com/new",
  event_types: ["library.scanned"],
  created_by: "admin",
  created_at: 1_700_000_000,
  enabled: true,
};

function renderAdminWebhooks() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const webhooksRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/webhooks", component: AdminWebhooksPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([webhooksRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/webhooks"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  deleteMock.mockReset();
  testMock.mockReset();
});

describe("AdminWebhooksPage", () => {
  it("renders the webhooks manager with its title and add action", async () => {
    renderAdminWebhooks();

    expect(await screen.findByRole("heading", { name: strings.settings.webhooksTitle })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.settings.addWebhook })).toBeInTheDocument();
  });

  it("renders a webhook row with its URL and event badges", async () => {
    listGetMock.mockResolvedValue(apiOk({ items: [WEBHOOK] }));
    renderAdminWebhooks();

    expect(await screen.findByText(WEBHOOK.url)).toBeInTheDocument();
    expect(screen.getByText(eventLabel("library.scanned"))).toBeInTheDocument();
    expect(screen.getByText(eventLabel("stream.started"))).toBeInTheDocument();
  });

  it("creates a webhook through the dialog", async () => {
    listGetMock.mockResolvedValue(apiOk({ items: [] }));
    listPostMock.mockResolvedValue(apiOk(NEW_WEBHOOK));
    renderAdminWebhooks();

    fireEvent.click(await screen.findByRole("button", { name: strings.settings.addWebhook }));
    const dialog = screen.getByRole("dialog", { name: strings.settings.addWebhook });

    fireEvent.change(within(dialog).getByLabelText(strings.settings.url), {
      target: { value: "https://hooks.example.com/new" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: eventLabel("library.scanned") }));
    fireEvent.click(within(dialog).getByRole("button", { name: strings.settings.addWebhook }));

    await waitFor(() =>
      expect(listPostMock).toHaveBeenCalledWith({
        url: "https://hooks.example.com/new",
        event_types: ["library.scanned"],
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("surfaces a create failure in the dialog and keeps it open", async () => {
    listGetMock.mockResolvedValue(apiOk({ items: [] }));
    listPostMock.mockResolvedValue({
      data: undefined,
      error: { code: "unprocessable_entity", message: "invalid url" },
      response: new Response(),
    });
    renderAdminWebhooks();

    fireEvent.click(await screen.findByRole("button", { name: strings.settings.addWebhook }));
    const dialog = screen.getByRole("dialog", { name: strings.settings.addWebhook });

    fireEvent.change(within(dialog).getByLabelText(strings.settings.url), {
      target: { value: "https://hooks.example.com/new" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: eventLabel("library.scanned") }));
    fireEvent.click(within(dialog).getByRole("button", { name: strings.settings.addWebhook }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent("invalid url");
    expect(screen.getByRole("dialog", { name: strings.settings.addWebhook })).toBeInTheDocument();
  });

  it("confirms deletion of a webhook", async () => {
    listGetMock.mockResolvedValue(apiOk({ items: [WEBHOOK] }));
    deleteMock.mockResolvedValue(apiOk(undefined));
    renderAdminWebhooks();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.webhooks.deleteLabel(WEBHOOK.url) }));

    const dialog = screen.getByRole("dialog", { name: strings.admin.webhooks.deleteTitle });
    expect(within(dialog).getByText(strings.admin.webhooks.deleteBody)).toBeInTheDocument();

    fireEvent.click(within(dialog).getByRole("button", { name: strings.settings.delete }));
    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("wh-1"));
  });

  it("shows the delivered badge after a successful test delivery", async () => {
    listGetMock.mockResolvedValue(apiOk({ items: [WEBHOOK] }));
    testMock.mockResolvedValue(apiOk({ delivered: true }));
    renderAdminWebhooks();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.webhooks.test }));

    await waitFor(() => expect(testMock).toHaveBeenCalledWith("wh-1"));
    expect(await screen.findByText(strings.admin.webhooks.delivered)).toBeInTheDocument();
  });
});
