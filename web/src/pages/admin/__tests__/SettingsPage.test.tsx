import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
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
import { SettingsPage } from "@/pages/admin/SettingsPage";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SettingsResponse = components["schemas"]["SettingsResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("settings.list.get");
const updatePutMock = mocks("settings.update.put");
const deleteMock = mocks("settings.deleteById.delete");

const BANDWIDTH_POWER_LABEL = `${strings.settings.bandwidth} / ${strings.settings.power}`;

const SETTINGS: SettingsResponse = {
  editable: [
    { key: "server.name", value: "Mariner", source: "db", restart_required: false, kind: "string", section: "general" },
    { key: "auth.session_expiry_hours", value: 168, source: "file", restart_required: false, kind: "u64", section: "session" },
    { key: "log_level", value: "info", source: "default", restart_required: false, kind: "loglevel", section: "logging" },
    { key: "logging.format", value: "text", source: "env", restart_required: true, kind: "logformat", section: "logging" },
    { key: "downloads.ttl_seconds", value: 604800, source: "default", restart_required: false, kind: "u64", section: "downloads" },
    { key: "trickplay.enabled", value: true, source: "file", restart_required: false, kind: "bool", section: "playback" },
    { key: "activity_feed.retention_days", value: 30, source: "default", restart_required: false, kind: "u32", section: "events" },
  ],
  read_only: [
    { key: "server.bind_address", value: "0.0.0.0" },
    { key: "server.port", value: 7797 },
    { key: "oidc.enabled", value: false },
    { key: "providers.configured", value: ["tmdb", "musicbrainz"] },
  ],
};

function renderSettings() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const settingsRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/settings", component: SettingsPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([settingsRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/settings"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listGetMock.mockReset();
  updatePutMock.mockReset();
  deleteMock.mockReset();
});

describe("SettingsPage", () => {
  it("renders the settings hub with its seven tabs", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByRole("heading", { name: strings.settings.title })).toBeInTheDocument();
    expect(await screen.findByRole("tab", { name: strings.settings.general })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.settings.settings.session })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.settings.settings.logging })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.settings.downloads })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.settings.playback })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: strings.settings.settings.events })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: BANDWIDTH_POWER_LABEL })).toBeInTheDocument();
  });

  it("renders a card per editable general setting with badges, save, and reset", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByText(strings.settings.serverName)).toBeInTheDocument();
    expect(screen.getByText(`${strings.settings.settings.source}: ${strings.settings.settings.sourceDb}`)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: strings.settings.save }).length).toBeGreaterThan(0);
    expect(screen.getAllByRole("button", { name: strings.settings.settings.reset }).length).toBeGreaterThan(0);
  });

  it("shows the restart badge for restart-required settings", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    fireEvent.click(await screen.findByRole("tab", { name: strings.settings.settings.logging }));

    expect(await screen.findByText(strings.settings.settings.restartRequired)).toBeInTheDocument();
  });

  it("saves a setting through the update endpoint", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "server.name", value: "Films", source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.serverName);
    fireEvent.change(input, { target: { value: "Films" } });
    fireEvent.click(screen.getAllByRole("button", { name: strings.settings.save })[0]);

    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("server.name", { value: "Films" }));
  });

  it("shows the read-only server, OIDC, and providers cards on the general tab", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByText(strings.settings.settings.readOnlyCard)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.bindAddress)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.oidcCard)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.oidcNotConfigured)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.providersConfigured)).toBeInTheDocument();
    expect(screen.getByText("tmdb")).toBeInTheDocument();
  });

  it("renders the deferred bandwidth and power panels in the last tab", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    fireEvent.click(await screen.findByRole("tab", { name: BANDWIDTH_POWER_LABEL }));

    expect(await screen.findAllByText(strings.admin.comingSoon.title)).toHaveLength(2);
    expect(screen.getByText(`${strings.admin.comingSoon.body} (MAR-073)`)).toBeInTheDocument();
    expect(screen.getByText(`${strings.admin.comingSoon.body} (MAR-062)`)).toBeInTheDocument();
  });

  it("surfaces a settings fetch failure with a retry action", async () => {
    listGetMock.mockRejectedValue({ code: "internal", message: "database unavailable" });
    renderSettings();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
  });

  it("surfaces a save failure on the card via an alert", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue({
      data: undefined,
      error: { code: "unprocessable_entity", message: "unknown key" },
      response: new Response(),
    });
    renderSettings();

    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.serverName);
    fireEvent.change(input, { target: { value: "Films" } });
    fireEvent.click(screen.getAllByRole("button", { name: strings.settings.save })[0]);

    expect(await screen.findByRole("alert")).toHaveTextContent("unknown key");
  });

  it("resets a setting through the delete endpoint and re-syncs the value", async () => {
    const resetSettings: SettingsResponse = {
      ...SETTINGS,
      editable: SETTINGS.editable.map((setting) =>
        setting.key === "server.name" ? { ...setting, value: "Mariner" } : setting,
      ),
    };
    listGetMock.mockResolvedValueOnce(apiOk(SETTINGS)).mockResolvedValueOnce(apiOk(resetSettings));
    deleteMock.mockResolvedValue(
      apiOk({ key: "server.name", value: "Mariner", source: "default", restart_required: false, applied: true }),
    );
    renderSettings();

    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.serverName);
    fireEvent.change(input, { target: { value: "Films" } });
    fireEvent.click(screen.getByRole("button", { name: strings.settings.settings.reset }));

    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("server.name"));
    await waitFor(() => expect(input).toHaveValue("Mariner"));
  });

  it("disables save while a numeric input is empty", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    fireEvent.click(await screen.findByRole("tab", { name: strings.settings.settings.session }));
    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.settings.sessionExpiry);
    const saveButton = screen.getByRole("button", { name: strings.settings.save });

    expect(saveButton).toBeEnabled();
    fireEvent.change(input, { target: { value: "" } });
    expect(saveButton).toBeDisabled();
  });
});
