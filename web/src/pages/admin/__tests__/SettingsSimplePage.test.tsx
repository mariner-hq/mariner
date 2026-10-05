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
import { SettingsPage } from "@/pages/admin/SettingsPage";
import { SettingsSimplePage } from "@/pages/admin/SettingsSimplePage";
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

/** Only the keys the simple page owns — everything else is invisible there. */
const SETTINGS: SettingsResponse = {
  editable: [
    { key: "server.name", value: "Mariner", source: "db", restart_required: false, kind: "string", is_set: true, section: "general" },
    { key: "trickplay.enabled", value: true, source: "file", restart_required: false, kind: "bool", is_set: true, section: "playback" },
    { key: "enrichment.probe_enabled", value: true, source: "default", restart_required: true, kind: "bool", is_set: true, section: "enrichment" },
    { key: "hls.max_concurrent_sessions", value: 1, source: "default", restart_required: true, kind: "u32", is_set: true, section: "streaming" },
    { key: "hardware.encoding.enabled", value: true, source: "file", restart_required: true, kind: "bool", is_set: true, section: "hardware" },
    { key: "hardware.decoding.enabled", value: true, source: "file", restart_required: true, kind: "bool", is_set: true, section: "hardware" },
    { key: "downloads.ttl_seconds", value: 604800, source: "default", restart_required: false, kind: "u64", is_set: true, section: "downloads" },
    { key: "auth.session_expiry_hours", value: 168, source: "file", restart_required: false, kind: "u64", is_set: true, section: "session" },
    { key: "activity_feed.retention_days", value: 30, source: "default", restart_required: false, kind: "u32", is_set: true, section: "events" },
  ],
  read_only: [],
};

function renderSettings(initialPath = "/admin/settings/simple") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const settingsRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/settings", component: SettingsPage });
  const simpleRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/settings/simple", component: SettingsSimplePage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([settingsRoute, simpleRoute])])]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  listGetMock.mockReset();
  updatePutMock.mockReset();
});

describe("SettingsSimplePage", () => {
  it("renders plain-language sections with no technical keys, search box, or source badges", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByRole("heading", { name: strings.settings.title })).toBeInTheDocument();
    expect(await screen.findByText(strings.settings.simple.trickplay)).toBeInTheDocument();
    expect(screen.getByRole("region", { name: strings.settings.simple.server })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: strings.settings.simple.movies })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: strings.settings.simple.playback })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: strings.settings.simple.storage })).toBeInTheDocument();

    // No dotted registry keys, no advanced search, no provenance badges.
    expect(screen.queryByText("trickplay.enabled")).not.toBeInTheDocument();
    expect(screen.queryByLabelText(strings.settings.searchPlaceholder)).not.toBeInTheDocument();
    expect(screen.queryByText(/source:/i)).not.toBeInTheDocument();

    // The mode toggle reads "on" on the simple page.
    expect(screen.getByRole("switch", { name: strings.settings.simple.mode })).toBeChecked();
  });

  it("shows each row's explanation in a tooltip next to its label, not under it", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const moviesSection = await screen.findByRole("region", { name: strings.settings.simple.movies });
    const description = strings.settings.simple.trickplayDesc;
    // The explanation copy is hidden until the label's icon is hovered.
    expect(within(moviesSection).queryByText(description)).not.toBeInTheDocument();

    const label = within(moviesSection).getByText(strings.settings.simple.trickplay);
    const tooltipTarget = label.nextElementSibling;
    expect(tooltipTarget).not.toBeNull();
    fireEvent.mouseEnter(tooltipTarget!);
    expect(await within(moviesSection).findByText(description)).toBeInTheDocument();
  });

  it("converts raw values to whole days for the friendly inputs", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const storageSection = await screen.findByRole("region", { name: strings.settings.simple.storage });
    // 604800 s → 7 days, 168 h → 7 days, retention already in days.
    expect(within(storageSection).getByLabelText<HTMLInputElement>(strings.settings.simple.downloadTtl)).toHaveValue(7);
    expect(within(storageSection).getByLabelText<HTMLInputElement>(strings.settings.simple.sessionExpiry)).toHaveValue(7);
    expect(within(storageSection).getByLabelText<HTMLInputElement>(strings.settings.simple.activityRetention)).toHaveValue(30);
  });

  it("saves a toggled switch through its section footer", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "trickplay.enabled", value: false, source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const moviesSection = await screen.findByRole("region", { name: strings.settings.simple.movies });
    const trickplaySwitch = within(moviesSection).getByRole("switch", { name: strings.settings.simple.trickplay });
    expect(trickplaySwitch).toBeChecked();
    fireEvent.click(trickplaySwitch);

    fireEvent.click(within(moviesSection).getByRole("button", { name: strings.settings.save }));
    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("trickplay.enabled", { value: false }));
    // Only the dirty field is committed — the untouched probe toggle stays.
    expect(updatePutMock).toHaveBeenCalledTimes(1);
  });

  it("shows a restart badge only after saving a restart-required row", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "hardware.encoding.enabled", value: false, source: "db", restart_required: true, applied: true }),
    );
    renderSettings();

    const playbackSection = await screen.findByRole("region", { name: strings.settings.simple.playback });
    expect(within(playbackSection).queryByText(strings.settings.settings.restartRequired)).not.toBeInTheDocument();

    const hardwareSwitch = within(playbackSection).getByRole("switch", { name: strings.settings.simple.hardwareEncode });
    fireEvent.click(hardwareSwitch);
    fireEvent.click(within(playbackSection).getByRole("button", { name: strings.settings.save }));

    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("hardware.encoding.enabled", { value: false }));
    expect(await within(playbackSection).findByText(strings.settings.settings.restartRequired)).toBeInTheDocument();
  });

  it("clears a restart badge when the saved row is edited again", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "hardware.encoding.enabled", value: false, source: "db", restart_required: true, applied: true }),
    );
    renderSettings();

    const playbackSection = await screen.findByRole("region", { name: strings.settings.simple.playback });
    const hardwareSwitch = within(playbackSection).getByRole("switch", { name: strings.settings.simple.hardwareEncode });

    fireEvent.click(hardwareSwitch);
    fireEvent.click(within(playbackSection).getByRole("button", { name: strings.settings.save }));
    await within(playbackSection).findByText(strings.settings.settings.restartRequired);

    // The snapshot refetch re-syncs the untouched draft to the saved value
    // before the switch is touched again.
    await waitFor(() => expect(hardwareSwitch).toBeChecked());
    fireEvent.click(hardwareSwitch);
    expect(within(playbackSection).queryByText(strings.settings.settings.restartRequired)).not.toBeInTheDocument();
  });

  it("converts whole days back to the raw unit on save", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "downloads.ttl_seconds", value: 259200, source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const storageSection = await screen.findByRole("region", { name: strings.settings.simple.storage });
    const ttlInput = within(storageSection).getByLabelText<HTMLInputElement>(strings.settings.simple.downloadTtl);
    fireEvent.change(ttlInput, { target: { value: "3" } });
    fireEvent.click(within(storageSection).getByRole("button", { name: strings.settings.save }));

    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("downloads.ttl_seconds", { value: 259200 }));
  });

  it("disables save while a numeric row in the section is empty", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const storageSection = await screen.findByRole("region", { name: strings.settings.simple.storage });
    const ttlInput = within(storageSection).getByLabelText<HTMLInputElement>(strings.settings.simple.downloadTtl);
    const saveButton = within(storageSection).getByRole("button", { name: strings.settings.save });

    fireEvent.change(ttlInput, { target: { value: "" } });
    expect(saveButton).toBeDisabled();
    fireEvent.change(ttlInput, { target: { value: "7" } });
    expect(saveButton).toBeDisabled(); // back to the saved value — nothing dirty
    fireEvent.change(ttlInput, { target: { value: "14" } });
    expect(saveButton).toBeEnabled();
  });

  it("navigates to the advanced settings page through the header toggle", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    fireEvent.click(await screen.findByRole("switch", { name: strings.settings.simple.mode }));

    // The advanced page renders its search box and the full card set.
    expect(await screen.findByLabelText(strings.settings.searchPlaceholder)).toBeInTheDocument();
    expect(screen.getByRole("region", { name: strings.settings.settings.serverCard })).toBeInTheDocument();
  });

  it("surfaces a settings fetch failure with a retry action", async () => {
    listGetMock.mockRejectedValue({ code: "internal", message: "database unavailable" });
    renderSettings();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
  });
});
