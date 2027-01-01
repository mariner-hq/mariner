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
const validatePostMock = mocks("settings.providers.validate.post");
const deleteMock = mocks("settings.deleteById.delete");
const revokeAllMock = mocks("sessions.list.delete");

const CARD_SERVER = strings.settings.settings.serverCard;
const CARD_SIGNIN = strings.settings.settings.signInCard;
const CARD_SESSION = strings.settings.settings.session;
const CARD_LOGGING = strings.settings.settings.logging;
const CARD_DOWNLOADS = strings.settings.downloads;
const CARD_PLAYBACK = strings.settings.playback;
const CARD_MARKERS = strings.settings.settings.markersCard;
const CARD_HARDWARE = strings.settings.hardware;
const CARD_STREAMING = strings.settings.settings.streamingCard;
const CARD_ENRICHMENT = strings.settings.settings.enrichmentCard;
const CARD_EVENTS = strings.settings.settings.events;

const SETTINGS: SettingsResponse = {
  editable: [
    { key: "server.name", value: "Mariner", source: "db", restart_required: false, kind: "string", is_set: true, section: "general" },
    { key: "server.default_language", value: "en", source: "default", restart_required: false, kind: "string", is_set: true, section: "general" },
    { key: "oidc.auto_provision", value: true, source: "default", restart_required: true, kind: "bool", is_set: true, section: "signin" },
    { key: "auth.session_expiry_hours", value: 168, source: "file", restart_required: false, kind: "u64", is_set: true, section: "session" },
    { key: "log_level", value: "info", source: "default", restart_required: false, kind: "loglevel", is_set: true, section: "logging" },
    { key: "logging.format", value: "text", source: "env", restart_required: true, kind: "logformat", is_set: true, section: "logging" },
    { key: "downloads.ttl_seconds", value: 604800, source: "default", restart_required: false, kind: "u64", is_set: true, section: "downloads" },
    { key: "trickplay.enabled", value: true, source: "file", restart_required: false, kind: "bool", is_set: true, section: "playback" },
    { key: "trickplay.jpeg_quality", value: 3, source: "default", restart_required: false, kind: "u8", is_set: true, section: "playback" },
    { key: "trickplay.interval_seconds", value: 10, source: "default", restart_required: false, kind: "u32", is_set: true, section: "playback" },
    { key: "hls.segment_ttl_seconds", value: 3600, source: "default", restart_required: true, kind: "u64", is_set: true, section: "streaming" },
    { key: "streaming.playback_grant_renewal_seconds", value: 300, source: "default", restart_required: false, kind: "u64", is_set: true, section: "streaming" },
    { key: "hls.max_concurrent_sessions", value: 1, source: "default", restart_required: true, kind: "u32", is_set: true, section: "streaming" },
    { key: "markers.enabled", value: true, source: "file", restart_required: true, kind: "bool", is_set: true, section: "playback" },
    { key: "markers.auto_detect", value: true, source: "default", restart_required: true, kind: "bool", is_set: true, section: "playback" },
    { key: "markers.auto_detect_structural", value: true, source: "default", restart_required: true, kind: "bool", is_set: true, section: "playback" },
    { key: "markers.max_concurrent", value: 2, source: "default", restart_required: true, kind: "usize", is_set: true, section: "playback" },
    { key: "enrichment.metadata_language", value: "en-US", source: "default", restart_required: true, kind: "string", is_set: true, section: "enrichment" },
    { key: "enrichment.probe_enabled", value: true, source: "default", restart_required: true, kind: "bool", is_set: true, section: "enrichment" },
    { key: "enrichment.max_concurrent", value: 1, source: "default", restart_required: true, kind: "usize", is_set: true, section: "enrichment" },
    { key: "providers.tmdb.enabled", value: true, source: "default", restart_required: false, kind: "bool", is_set: true, section: "providers" },
    { key: "providers.tmdb.key", value: null, source: "default", restart_required: false, kind: "secret", is_set: false, section: "providers" },
    { key: "providers.tvdb.enabled", value: true, source: "default", restart_required: false, kind: "bool", is_set: true, section: "providers" },
    { key: "providers.tvdb.key", value: null, source: "default", restart_required: false, kind: "secret", is_set: false, section: "providers" },
    { key: "providers.tvmaze.enabled", value: false, source: "default", restart_required: false, kind: "bool", is_set: true, section: "providers" },
    { key: "hardware.encoding.enabled", value: true, source: "file", restart_required: true, kind: "bool", is_set: true, section: "hardware" },
    { key: "hardware.encoding.device", value: "nvenc:0", source: "file", restart_required: true, kind: "string", is_set: true, section: "hardware" },
    { key: "hardware.decoding.enabled", value: true, source: "file", restart_required: true, kind: "bool", is_set: true, section: "hardware" },
    { key: "hardware.decoding.device", value: "vaapi:1", source: "file", restart_required: true, kind: "string", is_set: true, section: "hardware" },
    { key: "activity_feed.retention_days", value: 30, source: "default", restart_required: false, kind: "u32", is_set: true, section: "events" },
  ],
  read_only: [
    { key: "server.bind_address", value: "0.0.0.0" },
    { key: "server.port", value: 7797 },
    { key: "database.path", value: "./data/mariner.db" },
    { key: "database.backups_dir", value: "./data/backups" },
    { key: "database.events_path", value: "./data/events.db" },
    { key: "logging.file", value: null },
    { key: "oidc.enabled", value: false },
    { key: "oidc.issuer_url", value: null },
    { key: "providers.configured", value: ["tmdb", "musicbrainz"] },
    {
      key: "hardware.devices",
      value: [
        { id: "nvenc:0", name: "NVIDIA GeForce RTX 3060", mechanism: "nvenc", index: 0, available: true },
        { id: "vaapi:1", name: "AMD GPU (renderD129)", mechanism: "vaapi", index: 1, available: true },
      ],
    },
  ],
  provider_gateway_pending: false,
};

function renderSettings() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const settingsRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/settings", component: SettingsPage });
  const simpleRoute = createRoute({ getParentRoute: () => shellRoute, path: "/admin/settings/simple", component: SettingsSimplePage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([settingsRoute, simpleRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/admin/settings"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

function serverCard() {
  return screen.getByRole("region", { name: CARD_SERVER });
}

beforeEach(() => {
  listGetMock.mockReset();
  updatePutMock.mockReset();
  validatePostMock.mockReset();
  deleteMock.mockReset();
  revokeAllMock.mockReset();
});

describe("SettingsPage", () => {
  it("renders every settings card under the page title", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByRole("heading", { name: strings.settings.title })).toBeInTheDocument();
    await screen.findByText(strings.settings.serverName);
    for (const card of [
      CARD_SERVER,
      CARD_SIGNIN,
      CARD_SESSION,
      CARD_LOGGING,
      CARD_DOWNLOADS,
      CARD_PLAYBACK,
      CARD_MARKERS,
      CARD_HARDWARE,
      CARD_STREAMING,
      CARD_ENRICHMENT,
      CARD_EVENTS,
    ]) {
      expect(screen.getByRole("region", { name: card })).toBeInTheDocument();
    }
  });

  it("keeps the selected country when changing the metadata language", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(apiOk({ key: "enrichment.metadata_language", value: "fr-CA", source: "db", restart_required: true }));
    renderSettings();
    const card = await screen.findByRole("region", { name: CARD_ENRICHMENT });
    const label = strings.settings.settings.metadataLanguage;
    fireEvent.change(within(card).getByLabelText(`${label}: ${strings.browse.filterCountry}`), { target: { value: "CA" } });
    fireEvent.change(within(card).getByLabelText(label), { target: { value: "fr" } });
    fireEvent.click(within(card).getByRole("button", { name: strings.settings.save }));
    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("enrichment.metadata_language", { value: "fr-CA" }));
  });

  it("edits the runtime default interface language from the Server card", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({
        key: "server.default_language",
        value: "fr",
        source: "db",
        restart_required: false,
        applied: true,
      }),
    );
    renderSettings();

    const select = await screen.findByLabelText(strings.settings.settings.defaultLanguage);
    expect(select).toHaveValue("en");
    expect(within(select).getByRole("option", { name: "Français" })).toBeInTheDocument();
    expect(within(select).getByRole("option", { name: "العربية" })).toBeInTheDocument();

    fireEvent.change(select, { target: { value: "fr" } });
    fireEvent.click(within(serverCard()).getByRole("button", { name: strings.settings.save }));
    await waitFor(() =>
      expect(updatePutMock).toHaveBeenCalledWith("server.default_language", { value: "fr" }),
    );
  });

  it("renders the Skip Intro / Credits card with its four settings", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const card = await screen.findByRole("region", { name: CARD_MARKERS });
    expect(within(card).getByText(strings.settings.settings.markersEnabled)).toBeInTheDocument();
    expect(within(card).getByText(strings.settings.settings.markersAutoDetect)).toBeInTheDocument();
    expect(within(card).getByText(strings.settings.settings.markersAutoDetectStructural)).toBeInTheDocument();
    expect(within(card).getByText(strings.settings.settings.markersMaxConcurrent)).toBeInTheDocument();
  });

  it("renders the editable settings with provenance but no restart badges before any save", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByLabelText(strings.settings.serverName)).toBeInTheDocument();
    expect(screen.getByText(`${strings.settings.settings.source}: ${strings.settings.settings.sourceDb}`)).toBeInTheDocument();
    expect(screen.getByText(`${strings.settings.settings.source}: ${strings.settings.settings.sourceEnv}`)).toBeInTheDocument();
    // Restart badges only appear after a save — none should show on mount.
    expect(screen.queryByText(strings.settings.settings.restartRequired)).not.toBeInTheDocument();
    expect(screen.getByLabelText(strings.settings.settings.hlsTtl)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.settings.settings.hlsMaxConcurrentSessions)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.settings.settings.enrichmentMaxConcurrent)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.settings.settings.providerTvmaze)).not.toBeChecked();
  });

  it("shows field descriptions in a tooltip next to the label, not under the field", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const sessionCard = await screen.findByRole("region", { name: CARD_SESSION });
    const hint = strings.settings.settings.sessionExpiryHint;
    // The hint copy is hidden until the label's explainer icon is hovered.
    expect(within(sessionCard).queryByText(hint)).not.toBeInTheDocument();

    fireEvent.mouseEnter(
      within(sessionCard).getByRole("button", {
        name: `${strings.common.moreInfo}: ${strings.settings.settings.sessionExpiry}`,
      }),
    );
    expect(await within(sessionCard).findByText(hint)).toBeInTheDocument();
  });

  it("shows a restart badge only after saving a restart-required field", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "hardware.encoding.device", value: "none", source: "db", restart_required: true, applied: true }),
    );
    renderSettings();

    const hardwareCard = await screen.findByRole("region", { name: CARD_HARDWARE });
    expect(within(hardwareCard).queryByText(strings.settings.settings.restartRequired)).not.toBeInTheDocument();

    const driverSelect = within(hardwareCard).getByLabelText(strings.settings.settings.hardwareEncodeDriver);
    fireEvent.change(driverSelect, { target: { value: "none" } });
    fireEvent.click(within(hardwareCard).getByRole("button", { name: strings.settings.save }));

    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("hardware.encoding.device", { value: "none" }));
    expect(within(hardwareCard).getByText(strings.settings.settings.restartRequired)).toBeInTheDocument();
  });

  it("clears a restart badge when the saved field is edited again", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "hardware.encoding.device", value: "none", source: "db", restart_required: true, applied: true }),
    );
    renderSettings();

    const hardwareCard = await screen.findByRole("region", { name: CARD_HARDWARE });
    const driverSelect = within(hardwareCard).getByLabelText(strings.settings.settings.hardwareEncodeDriver);

    fireEvent.change(driverSelect, { target: { value: "none" } });
    fireEvent.click(within(hardwareCard).getByRole("button", { name: strings.settings.save }));
    await waitFor(() => expect(within(hardwareCard).getByText(strings.settings.settings.restartRequired)).toBeInTheDocument());

    fireEvent.change(driverSelect, { target: { value: "none" } });
    expect(within(hardwareCard).queryByText(strings.settings.settings.restartRequired)).not.toBeInTheDocument();
  });

  it("saves the playback grant interval in Streaming without a restart", async () => {
    const key = "streaming.playback_grant_renewal_seconds";
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key, value: 180, source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const card = within(await screen.findByRole("region", { name: CARD_STREAMING }));
    const input = card.getByLabelText(strings.settings.settings.grantRenewal);
    fireEvent.change(input, { target: { value: "180" } });
    fireEvent.click(card.getByRole("button", { name: strings.settings.save }));
    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith(key, { value: 180 }));
    expect(card.queryByText(strings.settings.settings.restartRequired)).not.toBeInTheDocument();
  });

  it("saves a changed setting through its card footer", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "server.name", value: "Films", source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.serverName);
    fireEvent.change(input, { target: { value: "Films" } });
    fireEvent.click(within(serverCard()).getByRole("button", { name: strings.settings.save }));

    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("server.name", { value: "Films" }));
  });

  it("saves every dirty field in a card with one click", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "log_level", value: "debug", source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const loggingCard = await screen.findByRole("region", { name: CARD_LOGGING });
    const levelSelect = within(loggingCard).getByLabelText(strings.settings.logLevel);
    fireEvent.change(levelSelect, { target: { value: "debug" } });
    const formatSelect = within(loggingCard).getByLabelText(strings.settings.settings.logFormat);
    fireEvent.change(formatSelect, { target: { value: "json" } });

    fireEvent.click(within(loggingCard).getByRole("button", { name: strings.settings.save }));

    await waitFor(() => expect(updatePutMock).toHaveBeenCalledWith("log_level", { value: "debug" }));
    expect(updatePutMock).toHaveBeenCalledWith("logging.format", { value: "json" });
  });

  it("shows the read-only server rows, OIDC status, and providers", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findByText(strings.settings.settings.bindAddress)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.port)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.eventsPath)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.oidcNotConfigured)).toBeInTheDocument();
    expect(screen.getByText(strings.settings.settings.providersConfigured)).toBeInTheDocument();
    expect(screen.getByText("tmdb")).toBeInTheDocument();
  });

  it("ends every other session through the confirm dialog", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    revokeAllMock.mockResolvedValue(apiOk(undefined));
    renderSettings();

    fireEvent.click(await screen.findByRole("button", { name: strings.settings.endAllSessions }));
    const dialog = screen.getByRole("dialog", { name: strings.settings.endAllSessionsTitle });
    expect(within(dialog).getByText(strings.settings.endAllSessionsBody)).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: strings.settings.endAllSessions }));

    await waitFor(() => expect(revokeAllMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("filters cards by the search box", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const search = await screen.findByLabelText(strings.settings.searchPlaceholder);
    fireEvent.change(search, { target: { value: "trickplay" } });

    expect(screen.getByRole("region", { name: CARD_PLAYBACK })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: CARD_SERVER })).not.toBeInTheDocument();

    fireEvent.change(search, { target: { value: "zzz-none" } });
    expect(screen.getByText(strings.settings.searchNoResults("zzz-none"))).toBeInTheDocument();
  });

  it("navigates to the simple settings page through the header toggle", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const toggle = await screen.findByRole("switch", { name: strings.settings.simple.mode });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);

    expect(await screen.findByRole("heading", { name: strings.settings.simple.movies })).toBeInTheDocument();
    expect(screen.queryByLabelText(strings.settings.searchPlaceholder)).not.toBeInTheDocument();
  });

  it("surfaces a save failure inline on the card via an alert", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue({
      data: undefined,
      error: { code: "unprocessable_entity", message: "unknown key" },
      response: new Response(),
    });
    renderSettings();

    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.serverName);
    fireEvent.change(input, { target: { value: "Films" } });
    fireEvent.click(within(serverCard()).getByRole("button", { name: strings.settings.save }));

    expect(await screen.findByRole("alert")).toHaveTextContent("unknown key");
  });

  it("resets a DB override through the card footer and re-syncs the value", async () => {
    const resetSettings: SettingsResponse = {
      ...SETTINGS,
      editable: SETTINGS.editable.map((setting) =>
        setting.key === "server.name" ? { ...setting, value: "Mariner", source: "default" } : setting,
      ),
    };
    listGetMock.mockResolvedValueOnce(apiOk(SETTINGS)).mockResolvedValueOnce(apiOk(resetSettings));
    deleteMock.mockResolvedValue(
      apiOk({ key: "server.name", value: "Mariner", source: "default", restart_required: false, applied: true }),
    );
    renderSettings();

    const input = await screen.findByLabelText<HTMLInputElement>(strings.settings.serverName);
    fireEvent.change(input, { target: { value: "Films" } });
    fireEvent.click(within(serverCard()).getByRole("button", { name: strings.settings.settings.reset }));

    await waitFor(() => expect(deleteMock).toHaveBeenCalledWith("server.name"));
    await waitFor(() => expect(input).toHaveValue("Mariner"));
  });

  it("disables save while a numeric input in the card is empty", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const sessionCard = await screen.findByRole("region", { name: CARD_SESSION });
    const input = within(sessionCard).getByLabelText<HTMLInputElement>(strings.settings.settings.sessionExpiry);
    const saveButton = within(sessionCard).getByRole("button", { name: strings.settings.save });

    expect(saveButton).toBeDisabled();
    fireEvent.change(input, { target: { value: "" } });
    expect(saveButton).toBeDisabled();
    fireEvent.change(input, { target: { value: "24" } });
    expect(saveButton).toBeEnabled();
  });

  it("tests TMDb and TVDb keys from the Enrichment card", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    validatePostMock.mockResolvedValue(apiOk({ status: "valid" }));
    renderSettings();

    const input = await screen.findByLabelText(strings.settings.settings.providerTmdbKey);
    fireEvent.change(input, { target: { value: "tmdb-token" } });
    const card = screen.getByRole("region", { name: CARD_ENRICHMENT });
    fireEvent.click(
      within(card).getByRole("button", {
        name: strings.providers.testKeyFor(strings.settings.settings.providerTmdbKey),
      }),
    );

    await waitFor(() =>
      expect(validatePostMock).toHaveBeenCalledWith("tmdb", { key: "tmdb-token" }),
    );
    expect(await screen.findByText(strings.providers.valid)).toBeInTheDocument();

    const tvdbInput = within(card).getByLabelText(strings.settings.settings.providerTvdbKey);
    fireEvent.change(tvdbInput, { target: { value: "tvdb-token" } });
    fireEvent.click(
      within(card).getByRole("button", {
        name: strings.providers.testKeyFor(strings.settings.settings.providerTvdbKey),
      }),
    );
    await waitFor(() =>
      expect(validatePostMock).toHaveBeenCalledWith("tvdb", { key: "tvdb-token" }),
    );
  });

  it("shows stored rejected and unverified provider dispositions", async () => {
    listGetMock.mockResolvedValue(
      apiOk({
        ...SETTINGS,
        editable: SETTINGS.editable.map((setting) => {
          if (setting.key === "providers.tmdb.key") {
            return { ...setting, is_set: true, credential_status: "rejected" as const };
          }
          if (setting.key === "providers.tvdb.key") {
            return { ...setting, is_set: true, credential_status: "unverified" as const };
          }
          return setting;
        }),
      }),
    );
    renderSettings();

    const card = await screen.findByRole("region", { name: CARD_ENRICHMENT });
    expect(await within(card).findByText(strings.providers.storedRejected)).toBeInTheDocument();
    expect(within(card).getByText(strings.providers.storedUnverified)).toBeInTheDocument();
    expect(
      within(card).getByLabelText(strings.settings.settings.providerTmdbKey),
    ).toHaveAttribute("aria-invalid", "true");
  });

  it("surfaces provider gateway rebuild progress and failures", async () => {
    listGetMock.mockResolvedValue(
      apiOk({
        ...SETTINGS,
        provider_gateway_pending: true,
        provider_gateway_error:
          "Provider configuration for tmdb was rejected; provider omitted from the active gateway.",
      }),
    );
    renderSettings();

    expect(
      await screen.findByText(strings.settings.providerGatewayPending),
    ).toHaveAttribute("role", "status");
    expect(
      screen.getByText(/Provider configuration for tmdb was rejected/),
    ).toHaveAttribute("role", "alert");
  });

  it("shows invalid and unverified key check results in the Enrichment card", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    validatePostMock
      .mockResolvedValueOnce({
        data: undefined,
        error: { code: "invalid_credentials", message: "TMDb authentication failed" },
        response: new Response(),
      })
      .mockResolvedValueOnce(apiOk({ status: "unverified" }));
    renderSettings();

    const input = await screen.findByLabelText(strings.settings.settings.providerTmdbKey);
    fireEvent.change(input, { target: { value: "bad-token" } });
    const card = screen.getByRole("region", { name: CARD_ENRICHMENT });
    fireEvent.click(
      within(card).getByRole("button", {
        name: strings.providers.testKeyFor(strings.settings.settings.providerTmdbKey),
      }),
    );
    expect(
      await screen.findByText(strings.providers.invalid("TMDb authentication failed")),
    ).toBeInTheDocument();

    const tvdbInput = within(card).getByLabelText(strings.settings.settings.providerTvdbKey);
    fireEvent.change(tvdbInput, { target: { value: "tvdb-token" } });
    fireEvent.click(
      within(card).getByRole("button", {
        name: strings.providers.testKeyFor(strings.settings.settings.providerTvdbKey),
      }),
    );
    expect(await screen.findByText(strings.providers.unverified)).toBeInTheDocument();
  });

  it("toggles the TVmaze opt-in from the Enrichment card", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    updatePutMock.mockResolvedValue(
      apiOk({ key: "providers.tvmaze.enabled", value: true, source: "db", restart_required: false, applied: true }),
    );
    renderSettings();

    const card = await screen.findByRole("region", { name: CARD_ENRICHMENT });
    const toggle = within(card).getByRole("switch", { name: strings.settings.settings.providerTvmaze });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);
    fireEvent.click(within(card).getByRole("button", { name: strings.settings.save }));

    await waitFor(() =>
      expect(updatePutMock).toHaveBeenCalledWith("providers.tvmaze.enabled", { value: true }),
    );
  });

  it("shows v4 TMDb and project-scoped TVDb credential hints", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    const card = await screen.findByRole("region", { name: CARD_ENRICHMENT });
    fireEvent.mouseEnter(
      within(card).getByRole("button", {
        name: `${strings.common.moreInfo}: ${strings.settings.settings.providerTmdbKey}`,
      }),
    );
    const tmdbHint = await within(card).findByText(strings.settings.settings.providerTmdbKeyHint);
    expect(tmdbHint).toBeInTheDocument();
    expect(strings.settings.settings.providerTmdbKeyHint).toContain("v4");
    expect(strings.settings.settings.providerTmdbKeyHint).not.toContain("v3");
    fireEvent.mouseLeave(
      within(card).getByRole("button", {
        name: `${strings.common.moreInfo}: ${strings.settings.settings.providerTmdbKey}`,
      }),
    );

    fireEvent.mouseEnter(
      within(card).getByRole("button", {
        name: `${strings.common.moreInfo}: ${strings.settings.settings.providerTvdbKey}`,
      }),
    );
    expect(
      await within(card).findByText(strings.settings.settings.providerTvdbKeyHint),
    ).toBeInTheDocument();
    expect(strings.settings.settings.providerTvdbKeyHint).toContain("project-scoped");
    expect(strings.settings.settings.providerTvdbKeyHint).toContain("subscriber PIN");
  });

  it("renders the deferred bandwidth and power panels", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));
    renderSettings();

    expect(await screen.findAllByText(strings.admin.comingSoon.title)).toHaveLength(2);
    expect(screen.getAllByText(strings.admin.comingSoon.body)).toHaveLength(2);
  });

  it("surfaces a settings fetch failure with a retry action", async () => {
    listGetMock.mockRejectedValue({ code: "internal", message: "database unavailable" });
    renderSettings();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
  });
});
