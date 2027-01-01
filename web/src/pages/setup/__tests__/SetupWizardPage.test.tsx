import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";

// Imports are safe here: no @/lib/client dependency.

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makeLibrary, makeDetectedFolder } from "@/test/factories";
import { authSession, noSession } from "@/test/mocks/auth";
import type * as TanStackRouter from "@tanstack/react-router";

// vi.mock calls must come before the module imports below.

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
}));

const { clientRef, navigateMock } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
  navigateMock: vi.fn(),
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigateMock };
});

import { SetupWizardPage } from "../SetupWizardPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";

const mocks = createClientMocks(clientRef.current!);

const LIBRARY = makeLibrary({ name: "movies" });
const DETECTED = [makeDetectedFolder()];
const ADMIN_USER = { id: "u1", username: "admin", display_name: "Admin", is_admin: true };

let view: ReturnType<typeof renderWithProvider> | undefined;

beforeEach(async () => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  mocks("libraries.list.get").mockReset();
  mocks("libraries.list.post").mockReset();
  mocks("libraries.detect_folders.get").mockReset();
  mocks("libraries.scan.post").mockReset();
  mocks("libraries.scan.cancel.post").mockReset();
  mocks("settings.update.put").mockReset();
  mocks("settings.list.get").mockReset();
  mocks("settings.list.get").mockResolvedValue(
    apiOk({ editable: [], read_only: [] }),
  );
  mocks("settings.providers.validate.post").mockReset();
  mocks("admin.setup.get").mockReset().mockResolvedValue(apiOk({ setup_completed: false, has_libraries: false }));
  mocks("admin.setup.put").mockReset().mockResolvedValue({ response: new Response(null, { status: 204 }) });
  navigateMock.mockReset();

  // A fresh server: the first-run gate only opens while no libraries exist.
  mocks("libraries.list.get").mockResolvedValue(apiOk([]));

  const { useCurrentUser } = await import("@/hooks/use-auth");
  vi.mocked(useCurrentUser).mockReturnValue({ ...authSession(ADMIN_USER) } as never);
});

afterEach(() => {
  view?.unmount();
  view = undefined;
  vi.unstubAllGlobals();
});

async function goToProviders() {
  fireEvent.click(await screen.findByRole("button", { name: strings.setup.getStarted }));
  await screen.findByRole("heading", { name: strings.setup.providers.title });
  await waitFor(() =>
    expect(screen.queryByText(strings.setup.providers.checkingKeys)).not.toBeInTheDocument(),
  );
}

async function goToFolders() {
  await goToProviders();
  fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
  await screen.findByRole("heading", { name: strings.setup.addFolders });
}

async function goToScan() {
  await goToFolders();
  fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
  await screen.findByText(strings.setup.scanning);
}

function emitScan(name: string, payload: Record<string, unknown>): void {
  act(() => {
    FakeEventSource.instances[0].emit(name, payload);
  });
}

describe("SetupWizardPage", () => {
  it("renders the first-run setup wizard with its welcome step and four-step progress", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    view = renderWithProvider(<SetupWizardPage />);
    expect(await screen.findByRole("heading", { name: strings.setup.getStarted })).toBeInTheDocument();
    expect(screen.getByText(strings.setup.brand)).toBeInTheDocument();
    expect(screen.getByText(strings.setup.step(1, 4))).toBeInTheDocument();
  });

  it("advances from welcome to the providers step", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    expect(screen.getByText(strings.setup.step(2, 4))).toBeInTheDocument();
    expect(screen.getByText(strings.setup.providers.tmdbCredentialType)).toBeInTheDocument();
  });

  it("redirects a sessionless visitor before requesting setup data", async () => {
    const { useCurrentUser } = await import("@/hooks/use-auth");
    vi.mocked(useCurrentUser).mockReturnValue(noSession() as never);
    view = renderWithProvider(<SetupWizardPage />);
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/login" }));
    expect(mocks("admin.setup.get")).not.toHaveBeenCalled();
  });

  it("keeps the current step on a failed completion and lets the admin retry", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("admin.setup.put").mockRejectedValueOnce(new Error("offline"));
    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();
    fireEvent.click(screen.getByRole("button", { name: strings.setup.skipSetup }));
    expect(await screen.findByText(strings.setup.completionError)).toBeInTheDocument();
    expect(screen.getByText(strings.setup.step(3, 4))).toBeInTheDocument();
    expect(navigateMock).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });

  it("skips the wizard, marks setup complete, and goes home (P15.1)", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    fireEvent.click(await screen.findByRole("button", { name: strings.setup.skipSetup }));

    await waitFor(() => expect(mocks("admin.setup.put")).toHaveBeenCalledOnce());
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });

  it("advances from the providers step to folders when skipped", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    fireEvent.click(screen.getByRole("button", { name: strings.setup.skipStep }));

    expect(await screen.findByRole("heading", { name: strings.setup.addFolders })).toBeInTheDocument();
    expect(screen.getByText(strings.setup.step(3, 4))).toBeInTheDocument();
    expect(navigateMock).not.toHaveBeenCalled();
  });

  it("tests and saves a TMDb key from the providers step", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.providers.validate.post").mockResolvedValue(apiOk({ status: "valid" }));
    mocks("settings.update.put").mockResolvedValue(
      apiOk({ key: "providers.tmdb.key", value: null, source: "db", restart_required: false, applied: true }),
    );

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    const input = screen.getByLabelText(strings.setup.providers.tmdbKeyLabel);
    fireEvent.change(input, { target: { value: "tmdb-token" } });
    fireEvent.click(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      }),
    );

    await waitFor(() =>
      expect(mocks("settings.providers.validate.post")).toHaveBeenCalledWith("tmdb", { key: "tmdb-token" }),
    );
    expect(await screen.findByText(strings.providers.valid)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    await waitFor(() =>
      expect(mocks("settings.update.put")).toHaveBeenCalledWith("providers.tmdb.key", { value: "tmdb-token" }),
    );
    expect(await screen.findByRole("heading", { name: strings.setup.addFolders })).toBeInTheDocument();
  });

  it("keeps the providers step open when a saved key is rejected", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.update.put").mockResolvedValue({
      data: undefined,
      error: { code: "invalid_credentials", message: "TMDb authentication failed" },
      response: new Response(),
    });

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    fireEvent.change(screen.getByLabelText(strings.setup.providers.tmdbKeyLabel), {
      target: { value: "bad-token" },
    });
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    expect(
      await screen.findByText(strings.setup.providers.saveFailed("TMDb authentication failed")),
    ).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.setup.providers.title })).toBeInTheDocument();
  });

  it("shows an env backed TMDb key as set, hints on override, and continues without writing", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.list.get").mockResolvedValue(
      apiOk({
        editable: [
          {
            key: "providers.tmdb.key",
            value: null,
            source: "env",
            restart_required: false,
            kind: "secret",
            is_set: true,
            section: "providers",
            credential_status: "valid",
          },
        ],
        read_only: [],
      }),
    );

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();

    const input = screen.getByLabelText(strings.setup.providers.tmdbKeyLabel);
    expect(input).toHaveAttribute("placeholder", strings.settings.secretSetPlaceholder);
    expect(screen.getByText(strings.setup.providers.sourceEnv)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.settings.secretClear })).toBeNull();
    expect(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      }),
    ).toBeDisabled();

    fireEvent.change(input, { target: { value: "replacement" } });
    expect(screen.getByText(strings.setup.providers.overrideEnv)).toBeInTheDocument();
    fireEvent.change(input, { target: { value: "" } });

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    expect(await screen.findByRole("heading", { name: strings.setup.addFolders })).toBeInTheDocument();
    expect(mocks("settings.update.put")).not.toHaveBeenCalled();
  });

  it("shows a file backed key as set and skips without writing an override", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.list.get").mockResolvedValue(
      apiOk({
        editable: [
          {
            key: "providers.tvdb.key",
            value: null,
            source: "file",
            restart_required: false,
            kind: "secret",
            is_set: true,
            section: "providers",
            credential_status: "unverified",
          },
        ],
        read_only: [],
      }),
    );

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();

    expect(screen.getByLabelText(strings.setup.providers.tvdbKeyLabel)).toHaveAttribute(
      "placeholder",
      strings.settings.secretSetPlaceholder,
    );
    expect(screen.getByText(strings.setup.providers.sourceFile)).toBeInTheDocument();
    expect(screen.getByText(strings.providers.storedUnverified)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.skipStep }));
    expect(await screen.findByRole("heading", { name: strings.setup.addFolders })).toBeInTheDocument();
    expect(mocks("settings.update.put")).not.toHaveBeenCalled();
  });

  it("gates the providers step while the settings snapshot loads", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    let resolveSettings: ((value: unknown) => void) | undefined;
    const pending = new Promise((resolve) => {
      resolveSettings = resolve;
    });
    mocks("settings.list.get").mockReturnValueOnce(pending);

    view = renderWithProvider(<SetupWizardPage />);
    fireEvent.click(await screen.findByRole("button", { name: strings.setup.getStarted }));
    await screen.findByRole("heading", { name: strings.setup.providers.title });

    expect(screen.getByRole("status")).toHaveTextContent(strings.setup.providers.checkingKeys);
    const input = screen.getByLabelText(strings.setup.providers.tmdbKeyLabel);
    expect(input).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.skipStep })).toBeEnabled();

    await act(async () => {
      resolveSettings?.(
        apiOk({
          editable: [
            {
              key: "providers.tmdb.key",
              value: null,
              source: "env",
              restart_required: false,
              kind: "secret",
              is_set: true,
              section: "providers",
              credential_status: "valid",
            },
          ],
          read_only: [],
        }),
      );
      await pending;
    });
    expect(await screen.findByText(strings.setup.providers.sourceEnv)).toBeInTheDocument();
    expect(input).toBeEnabled();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeEnabled();
  });

  it("shows a snapshot error with Retry while keeping Skip available", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.list.get")
      .mockRejectedValueOnce({ code: "internal_server_error", message: "boom" })
      .mockResolvedValueOnce(
        apiOk({
          editable: [
            {
              key: "providers.tmdb.key",
              value: null,
              source: "env",
              restart_required: false,
              kind: "secret",
              is_set: true,
              section: "providers",
              credential_status: "valid",
            },
          ],
          read_only: [],
        }),
      );

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();

    expect(await screen.findByRole("alert")).toHaveTextContent(
      strings.setup.providers.settingsLoadFailed,
    );
    expect(screen.getByLabelText(strings.setup.providers.tmdbKeyLabel)).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.skipStep })).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    expect(await screen.findByText(strings.setup.providers.sourceEnv)).toBeInTheDocument();
    expect(mocks("settings.list.get")).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeEnabled();
  });

  it("keeps the loaded snapshot usable when a background refetch fails", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    let rejectRefetch: ((reason?: unknown) => void) | undefined;
    const failedRefetch = new Promise<never>((_, reject) => {
      rejectRefetch = reject;
    });
    mocks("settings.list.get")
      .mockResolvedValueOnce(
        apiOk({
          editable: [
            {
              key: "providers.tmdb.key",
              value: null,
              source: "env",
              restart_required: false,
              kind: "secret",
              is_set: true,
              section: "providers",
              credential_status: "valid",
            },
          ],
          read_only: [],
        }),
      )
      .mockReturnValueOnce(failedRefetch);

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    expect(screen.getByText(strings.setup.providers.sourceEnv)).toBeInTheDocument();

    act(() => {
      FakeEventSource.instances[0].emit("settings.updated", {});
    });
    await waitFor(() => expect(mocks("settings.list.get")).toHaveBeenCalledTimes(2));
    await act(async () => {
      rejectRefetch?.({ code: "internal_server_error", message: "boom" });
      try {
        await failedRefetch;
      } catch {
        // Expected rejection from the simulated failed refetch.
      }
      await Promise.resolve();
    });

    expect(screen.getByText(strings.setup.providers.sourceEnv)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.setup.providers.tmdbKeyLabel)).toBeEnabled();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeEnabled();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("persists the TVmaze opt-in toggle from the providers step", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.update.put").mockResolvedValue(
      apiOk({ key: "providers.tvmaze.enabled", value: true, source: "db", restart_required: false, applied: true }),
    );

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    const toggle = screen.getByRole("switch", { name: strings.setup.providers.tvmazeToggle });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);

    await waitFor(() =>
      expect(mocks("settings.update.put")).toHaveBeenCalledWith("providers.tvmaze.enabled", { value: true }),
    );
    await waitFor(() => expect(toggle).toBeChecked());
  });

  it("seeds the TVmaze toggle from the server settings snapshot", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("settings.list.get").mockResolvedValue(
      apiOk({
        editable: [
          {
            key: "providers.tvmaze.enabled",
            value: true,
            source: "db",
            restart_required: false,
            kind: "bool",
            is_set: true,
            section: "providers",
          },
        ],
        read_only: [],
      }),
    );

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    const toggle = screen.getByRole("switch", { name: strings.setup.providers.tvmazeToggle });
    await waitFor(() => expect(toggle).toBeChecked());
  });

  it("blocks continue and skip while the TVmaze toggle is saving", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    let resolveSave: ((value: unknown) => void) | undefined;
    const pending = new Promise((resolve) => {
      resolveSave = resolve;
    });
    mocks("settings.update.put").mockReturnValueOnce(pending);

    view = renderWithProvider(<SetupWizardPage />);
    await goToProviders();
    const toggle = screen.getByRole("switch", { name: strings.setup.providers.tvmazeToggle });
    fireEvent.click(toggle);
    await waitFor(() =>
      expect(mocks("settings.update.put")).toHaveBeenCalledWith("providers.tvmaze.enabled", { value: true }),
    );
    expect(screen.getByRole("button", { name: strings.setup.providers.saving })).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.skipStep })).toBeDisabled();

    await act(async () => {
      resolveSave?.(
        apiOk({ key: "providers.tvmaze.enabled", value: true, source: "db", restart_required: false, applied: true }),
      );
      await pending;
    });
  });

  it("waits for confirmed setup and library status after an outage", async () => {
    mocks("admin.setup.get").mockRejectedValueOnce(new Error("offline"));
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    view = renderWithProvider(<SetupWizardPage />);
    expect(await screen.findByText(strings.setup.statusError)).toBeInTheDocument();
    expect(screen.queryByText(strings.setup.brand)).not.toBeInTheDocument();
    expect(mocks("libraries.list.get")).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    expect(await screen.findByText(strings.setup.brand)).toBeInTheDocument();
  });

  it("redirects a completed admin away from the wizard to the admin dashboard", async () => {
    mocks("admin.setup.get").mockResolvedValue(apiOk({ setup_completed: true, has_libraries: false }));
    view = renderWithProvider(<SetupWizardPage />);

    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/admin/libraries" }));
  });

  it("redirects home when libraries already exist — first run is over", async () => {
    mocks("admin.setup.get").mockResolvedValue(apiOk({ setup_completed: false, has_libraries: true }));

    view = renderWithProvider(<SetupWizardPage />);

    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });

  it("redirects a standard user home", async () => {
    const { useCurrentUser } = await import("@/hooks/use-auth");
    vi.mocked(useCurrentUser).mockReturnValue({
      data: { id: "u2", username: "viewer", display_name: undefined, is_admin: false },
      error: undefined,
      isLoading: false,
    } as never);
    mocks("libraries.list.get").mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });

  it("pre-fills detected folders and creates a library per folder with the directory name", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();

    expect(screen.getByText("/media/movies")).toBeInTheDocument();
    expect(screen.getByText(/Movies · 100 B · 3 items/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    await waitFor(() =>
      expect(mocks("libraries.list.post")).toHaveBeenCalledWith({
        name: "movies",
        type: "movie",
        path: "/media/movies",
      }),
    );
    await screen.findByText(strings.setup.scanning);
    expect(mocks("libraries.scan.post")).toHaveBeenCalledWith("lib-1");
  });

  it("manual add applies the selected type chip", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    mocks("libraries.list.post").mockResolvedValue(
      apiOk(makeLibrary({ id: "lib-2", name: "tv", type: "tv", path: "/mnt/tv" })),
    );
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-2" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();

    fireEvent.change(screen.getByLabelText(strings.setup.folderPath), { target: { value: "/mnt/tv" } });
    fireEvent.click(screen.getByRole("button", { name: strings.libraryTypes.tv }));
    fireEvent.click(screen.getByRole("button", { name: strings.setup.addFolder }));

    expect(screen.getByText("/mnt/tv")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    await waitFor(() =>
      expect(mocks("libraries.list.post")).toHaveBeenCalledWith({ name: "tv", type: "tv", path: "/mnt/tv" }),
    );
    await screen.findByText(strings.setup.scanning);
  });

  it("shows a per-folder error and stays on step 2 when creation fails, then recovers on retry", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockRejectedValueOnce({
      code: "conflict",
      message: "a library named 'movies' already exists",
    });
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      strings.setup.addFailed("a library named 'movies' already exists"),
    );
    expect(screen.queryByText(strings.setup.scanning)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    await screen.findByText(strings.setup.scanning);
    expect(mocks("libraries.scan.post")).toHaveBeenCalledWith("lib-1");
  });

  it("drives the scan step from scripted SSE events to completion", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 142 });
    expect(screen.getByText(strings.setup.phaseFinding(142))).toBeInTheDocument();
    // The live region stays mounted during walk, with announcements paused so
    // per-tick counts are not read aloud.
    expect(screen.getByRole("status")).toHaveAttribute("aria-live", "off");

    // Pool events arrive during walk — they update counters, not the phase line.
    emitScan("probe.batch_progress", { library_id: "lib-1", done: 40, total: 120 });
    emitScan("enrichment.progress", { library_id: "lib-1", done: 20, total: 120, failed: 1 });

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 12,
      scan: { files_inserted: 120, issues: [{ path: "/a.mkv", message: "unreadable" }] },
    });

    // Background pools are still active: finishing, never complete.
    expect(screen.getByText(strings.setup.phaseFinishing)).toBeInTheDocument();
    expect(screen.queryByText(strings.setup.scanComplete)).not.toBeInTheDocument();
    expect(screen.queryByText(/✓ Complete/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.setup.continue })).not.toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgMetadata(20, 120, 1))).toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgProbe(40, 120))).toBeInTheDocument();
    expect(screen.getByText(strings.setup.issuesSummary(1))).toBeInTheDocument();

    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 120,
      total: 120,
      failed: 1,
      run_complete: true,
    });
    // Enrichment finished, probe still active: still finishing.
    expect(screen.queryByRole("button", { name: strings.setup.continue })).not.toBeInTheDocument();

    emitScan("probe.batch_progress", {
      library_id: "lib-1",
      done: 120,
      total: 120,
      failed: 0,
      run_complete: true,
    });

    expect(screen.getAllByText(/Scan complete/).length).toBeGreaterThan(0);
    expect(screen.getByText(`${strings.setup.phaseComplete} · 120 items found`)).toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgMetadataComplete(120, 120, 1))).toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgProbeComplete(120, 120))).toBeInTheDocument();

    // A duplicate terminal tick stays complete once (single heading).
    emitScan("probe.batch_progress", {
      library_id: "lib-1",
      done: 120,
      total: 120,
      failed: 0,
      run_complete: true,
    });
    expect(screen.getAllByRole("heading", { name: strings.setup.scanComplete })).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });

  it("shows enrichment failure paths in a hoverable tooltip", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 8,
      total: 17,
      failed: 2,
      failed_paths: ["/media/movies/Example Title (2020)/Example Title.mp4", "/media/tv/Corrupt/Corrupt S01E01.mkv"],
    });
    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 5,
      scan: { files_inserted: 120, issues: [] },
    });

    // The failure summary is visible.
    expect(
      screen.getByText(strings.setup.enrichFailuresSummary(2)),
    ).toBeInTheDocument();

    // Hovering reveals the failed filenames, extracted from the paths.
    const failureText = screen.getByText(strings.setup.enrichFailuresSummary(2));
    fireEvent.mouseOver(failureText);
    expect(await screen.findByText("Example Title.mp4")).toBeInTheDocument();
    expect(screen.getByText("Corrupt S01E01.mkv")).toBeInTheDocument();
  });

  it("hides pool lines when no events arrive (disabled pools / all already fresh)", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 2,
      scan: { files_inserted: 120, issues: [] },
    });

    expect(screen.queryByText(/Metadata/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Codec info/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Seek previews/)).not.toBeInTheDocument();

    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeInTheDocument();
  });

  it("shows only enrichment when probe and trickplay are disabled", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 2,
      scan: { files_inserted: 120, issues: [] },
    });
    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 5,
      total: 17,
    });

    expect(screen.getByText(/Metadata/)).toBeInTheDocument();
    expect(screen.queryByText(/Codec info/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Seek previews/)).not.toBeInTheDocument();
  });

  it("stays finishing after scan.completed until the probe terminal tick arrives", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 120 });
    emitScan("probe.batch_progress", {
      library_id: "lib-1",
      done: 120,
      total: 120,
      run_complete: false,
    });

    // Probe at 100% during walk — phase is still "walk".
    expect(screen.getByText(strings.setup.phaseFinding(120))).toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 30,
      scan: { files_inserted: 120, issues: [] },
    });
    expect(screen.getByText(strings.setup.phaseFinishing)).toBeInTheDocument();
    expect(screen.queryByText(strings.setup.scanComplete)).not.toBeInTheDocument();
    expect(screen.queryByText(/✓ Complete/)).not.toBeInTheDocument();
    expect(screen.getByText(strings.scan.bgProbe(120, 120))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.setup.continue })).not.toBeInTheDocument();

    emitScan("probe.batch_progress", {
      library_id: "lib-1",
      done: 120,
      total: 120,
      run_complete: true,
    });
    expect(screen.getAllByText(/Scan complete/).length).toBeGreaterThan(0);
    expect(screen.getByText(strings.scan.bgProbeComplete(120, 120))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeInTheDocument();
  });

  it("never renders Complete or checkmarks for a cancelled scan", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.cancelled", { library_id: "lib-1" });

    expect(screen.getByRole("heading", { name: strings.setup.scanCancelled })).toBeInTheDocument();
    expect(screen.queryByText(strings.setup.scanComplete)).not.toBeInTheDocument();
    expect(screen.queryByText(/✓ Complete/)).not.toBeInTheDocument();
  });

  it("stays in progress from the persisted running status until the terminal tick refetches done", async () => {
    const RUNNING = makeLibrary({
      id: "lib-1",
      name: "movies",
      scan_status: "idle",
      last_scan_at: 100,
      enrichment_status: "running",
      enrichment_done: 0,
      enrichment_total: 10,
      enrichment_failed: 0,
      probe_status: "idle",
    });
    const DONE = makeLibrary({
      ...RUNNING,
      enrichment_status: "done",
      enrichment_done: 10,
      enrichment_total: 10,
    });
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    let created = false;
    let completed = false;
    const listGet = mocks("libraries.list.get");
    listGet.mockReset();
    listGet.mockImplementation(async () => apiOk(!created ? [] : completed ? [DONE] : [RUNNING]));
    mocks("libraries.list.post").mockImplementationOnce(async () => {
      created = true;
      return apiOk(LIBRARY);
    });
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();
    await screen.findByText(DETECTED[0].path);
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    await screen.findByText(strings.setup.scanning);

    // Persisted running status is enough to keep the step in finishing even
    // without live SSE counters.
    await waitFor(() => expect(screen.getByText(strings.setup.phaseFinishing)).toBeInTheDocument());
    expect(screen.queryByText(strings.setup.scanComplete)).not.toBeInTheDocument();

    completed = true;
    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 10,
      total: 10,
      failed: 0,
      run_complete: true,
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: strings.setup.continue })).toBeInTheDocument(),
    );
    expect(screen.getByText(strings.scan.bgMetadataComplete(10, 10, 0))).toBeInTheDocument();
  });

  it("scans both libraries after a partial creation retry and identifies identical failures", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([
      makeDetectedFolder(),
      makeDetectedFolder({ path: "/media/tv", type: "tv" }),
    ]));
    mocks("libraries.list.post")
      .mockResolvedValueOnce(apiOk(LIBRARY))
      .mockResolvedValueOnce({ response: new Response(null, { status: 500 }) })
      .mockResolvedValueOnce(apiOk(makeLibrary({ id: "lib-2", name: "tv", type: "tv", path: "/media/tv" })));
    mocks("libraries.scan.post").mockResolvedValue({ response: new Response(null, { status: 503 }) });
    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    await screen.findByRole("alert");
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    const message = strings.setup.scanStartFailed(strings.error.generic);
    await waitFor(() => expect(screen.getAllByText(message)).toHaveLength(2));
    expect(screen.getByText("movies")).toBeVisible();
    expect(screen.getByText("tv")).toBeVisible();
    expect(mocks("libraries.list.post")).toHaveBeenCalledTimes(3);
    expect(mocks("libraries.scan.post")).toHaveBeenCalledWith("lib-1");
    expect(mocks("libraries.scan.post")).toHaveBeenCalledWith("lib-2");
  });

  it("aggregates two libraries into one bar and waits for both to finish", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(
      apiOk([
        makeDetectedFolder(),
        makeDetectedFolder({ path: "/media/tv", type: "tv", size_bytes: 200, item_count: 4 }),
      ]),
    );
    mocks("libraries.list.post").mockResolvedValueOnce(apiOk(LIBRARY));
    mocks("libraries.list.post").mockResolvedValueOnce(
      apiOk(makeLibrary({ id: "lib-2", name: "tv", type: "tv", path: "/media/tv" })),
    );
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 100 });
    emitScan("scan.started", { library_id: "lib-2" });
    emitScan("scan.walk_progress", { library_id: "lib-2", files_found: 42 });
    expect(screen.getByText(strings.setup.phaseFinding(142))).toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 5,
      scan: { files_inserted: 100, issues: [] },
    });
    // One complete, one still walking: phase is "walk".
    expect(screen.getByText(strings.setup.phaseFinding(142))).toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-2",
      duration_secs: 8,
      scan: { files_inserted: 42, issues: [] },
    });
    // Both complete, no background processing: phase is "complete".
    expect(screen.getAllByText(/Scan complete/).length).toBeGreaterThan(0);
    expect(screen.getByText(`${strings.setup.phaseComplete} · 142 items found`)).toBeInTheDocument();
  });

  it("allows retry when scan cancellation returns an empty 500", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));
    mocks("libraries.scan.cancel.post")
      .mockResolvedValueOnce({ response: new Response(null, { status: 500 }) })
      .mockResolvedValue(apiOk(undefined));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    fireEvent.click(screen.getByRole("button", { name: strings.setup.cancelScan }));

    expect(await screen.findByText(strings.error.generic)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.setup.cancelScan }));
    await waitFor(() => expect(mocks("libraries.scan.cancel.post")).toHaveBeenNthCalledWith(2, "lib-1"));
  });

  it("continues home once the scan completes", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));
    mocks("libraries.scan.cancel.post").mockResolvedValue(apiOk(undefined));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 3,
      scan: { issues: [], files_inserted: 10 },
    });

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    // The scan step is the last one, so no cancel ever fires.
    expect(mocks("libraries.scan.cancel.post")).not.toHaveBeenCalled();
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });
});
