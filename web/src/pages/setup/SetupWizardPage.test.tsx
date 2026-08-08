import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { SetupWizardPage } from "./SetupWizardPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
}));

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: {
        get: vi.fn(),
        post: vi.fn(),
      },
      detect_folders: { get: vi.fn() },
      scan: {
        post: vi.fn(),
        cancel: { post: vi.fn() },
      },
    },
  },
}));

const { navigateMock } = vi.hoisted(() => ({ navigateMock: vi.fn() }));
import { client } from "@/lib/client";

// The wizard only calls useNavigate — no router context needed in tests.
import type * as TanStackRouter from "@tanstack/react-router";

vi.mock("@tanstack/react-router", async (importOriginal) => {
  const actual = await importOriginal<typeof TanStackRouter>();
  return { ...actual, useNavigate: () => navigateMock };
});

const listGetMock = vi.mocked(client.libraries.list.get);
const createMock = vi.mocked(client.libraries.list.post);
const detectMock = vi.mocked(client.libraries.detect_folders.get);
const scanMock = vi.mocked(client.libraries.scan.post);
const cancelMock = vi.mocked(client.libraries.scan.cancel.post);

/**
 * Minimal EventSource stand-in (same shape as use-event-source.test): jsdom
 * doesn't implement it, and the wizard's scan step only needs named messages.
 */
class FakeEventSource {
  static instances: FakeEventSource[] = [];
  listeners = new Map<string, Set<(event: MessageEvent<string>) => void>>();

  constructor(public url: string) {
    FakeEventSource.instances.push(this);
  }

  addEventListener(name: string, fn: (event: MessageEvent<string>) => void): void {
    const set = this.listeners.get(name) ?? new Set();
    set.add(fn);
    this.listeners.set(name, set);
  }

  removeEventListener(name: string, fn: (event: MessageEvent<string>) => void): void {
    this.listeners.get(name)?.delete(fn);
  }

  close(): void {}

  emit(name: string, data: string): void {
    this.listeners.get(name)?.forEach((fn) => fn(new MessageEvent(name, { data })));
  }
}

function emitScan(name: string, payload: Record<string, unknown>): void {
  act(() => {
    // The server embeds the event name in the payload (serializer) and the
    // `event:` field routes the message — the reducer keys on payload.event.
    FakeEventSource.instances[0].emit(name, JSON.stringify({ event: name, ...payload }));
  });
}

const LIBRARY = {
  id: "lib-1",
  name: "movies",
  type: "movie",
  path: "/media/movies",
  last_scan_at: null,
  scan_status: "idle",
  item_count: 0,
  created_at: 0,
  updated_at: 0,
};

const DETECTED = [{ path: "/media/movies", type: "movie", size_bytes: 100, item_count: 3 }];

let view: ReturnType<typeof renderWithProvider> | undefined;

const ADMIN_USER = { id: "u1", username: "admin", display_name: "Admin", is_admin: true };

beforeEach(async () => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  listGetMock.mockReset();
  createMock.mockReset();
  detectMock.mockReset();
  scanMock.mockReset();
  cancelMock.mockReset();
  navigateMock.mockReset();
  // A fresh server: the first-run gate only opens while no libraries exist.
  listGetMock.mockResolvedValue(apiOk([]));
  // Default admin session for every test; the standard-user test overrides it
  // persistently (mockReturnValue, not Once — the page re-renders once the
  // libraries query resolves, calling useCurrentUser again).
  const { useCurrentUser } = await import("@/hooks/use-auth");
  vi.mocked(useCurrentUser).mockReturnValue({
    data: ADMIN_USER,
    error: undefined,
    isLoading: false,
  } as never);
});

afterEach(() => {
  view?.unmount();
  view = undefined;
  vi.unstubAllGlobals();
});

async function goToFolders() {
  fireEvent.click(await screen.findByRole("button", { name: strings.setup.getStarted }));
}

/** Step through to the scan step: detected folders → create → step 3. */
async function goToScan() {
  await goToFolders();
  fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
  await screen.findByText(strings.setup.scanning);
}

describe("SetupWizardPage", () => {
  it("renders the first-run setup wizard with its welcome step", () => {
    detectMock.mockResolvedValue(apiOk([]));
    view = renderWithProvider(<SetupWizardPage />);
    expect(screen.getByRole("heading", { name: strings.setup.getStarted })).toBeInTheDocument();
    expect(screen.getByText(strings.setup.brand)).toBeInTheDocument();
  });

  it("lets a sessionless visitor through (register → wizard hop)", async () => {
    const { useCurrentUser } = await import("@/hooks/use-auth");
    vi.mocked(useCurrentUser).mockReturnValueOnce({
      data: undefined,
      error: { code: "unauthorized", message: "no session" },
      isLoading: false,
    } as never);
    detectMock.mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    expect(screen.getByRole("heading", { name: strings.setup.getStarted })).toBeInTheDocument();
  });

  it("skips the wizard and goes home (P15.1)", () => {
    detectMock.mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    fireEvent.click(screen.getByRole("button", { name: strings.setup.skipForNow }));

    expect(navigateMock).toHaveBeenCalledWith({ to: "/" });
  });

  it("redirects home when libraries already exist — first run is over", async () => {
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));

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
    listGetMock.mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    await waitFor(() => expect(navigateMock).toHaveBeenCalledWith({ to: "/" }));
  });

  it("pre-fills detected folders and creates a library per folder with the directory name", async () => {
    detectMock.mockResolvedValue(apiOk(DETECTED));
    createMock.mockResolvedValue(apiOk(LIBRARY));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();

    // The detected folder lands in the list with its probe metadata.
    expect(screen.getByText("/media/movies")).toBeInTheDocument();
    expect(screen.getByText(/Movies · 100 B · 3 items/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({
        name: "movies",
        type: "movie",
        path: "/media/movies",
      }),
    );
    await screen.findByText(strings.setup.scanning);
    expect(scanMock).toHaveBeenCalledWith("lib-1");
  });

  it("manual add applies the selected type chip", async () => {
    detectMock.mockResolvedValue(apiOk([]));
    createMock.mockResolvedValue(apiOk({ ...LIBRARY, id: "lib-2", name: "tv", type: "tv", path: "/mnt/tv" }));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-2" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();

    fireEvent.change(screen.getByLabelText(strings.setup.folderPath), { target: { value: "/mnt/tv" } });
    fireEvent.click(screen.getByRole("button", { name: strings.libraryTypes.tv }));
    fireEvent.click(screen.getByRole("button", { name: strings.setup.addFolder }));

    expect(screen.getByText("/mnt/tv")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({ name: "tv", type: "tv", path: "/mnt/tv" }),
    );
    await screen.findByText(strings.setup.scanning);
  });

  it("shows a per-folder error and stays on step 2 when creation fails, then recovers on retry", async () => {
    detectMock.mockResolvedValue(apiOk(DETECTED));
    createMock.mockRejectedValueOnce({ code: "conflict", message: "a library named 'movies' already exists" });
    createMock.mockResolvedValue(apiOk(LIBRARY));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToFolders();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      strings.setup.addFailed("a library named 'movies' already exists"),
    );
    // Still on step 2 — the failed row stays visible and the button re-enables.
    expect(screen.queryByText(strings.setup.scanning)).not.toBeInTheDocument();

    // Retry succeeds now (already-created rows are skipped).
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    await screen.findByText(strings.setup.scanning);
    expect(scanMock).toHaveBeenCalledWith("lib-1");
  });

  it("drives the scan step from scripted SSE events to completion", async () => {
    detectMock.mockResolvedValue(apiOk(DETECTED));
    createMock.mockResolvedValue(apiOk(LIBRARY));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 142 });
    expect(screen.getByText(strings.setup.phaseFinding(142))).toBeInTheDocument();

    emitScan("probe.batch_progress", { library_id: "lib-1", done: 40, total: 120 });
    expect(screen.getByText(strings.setup.phaseReading(40, 120))).toBeInTheDocument();

    emitScan("enrichment.progress", { library_id: "lib-1", done: 20, total: 120, failed: 1 });
    expect(screen.getByText(strings.setup.phaseFetching(20, 120))).toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 12,
      scan: { files_inserted: 120, issues: [{ path: "/a.mkv", message: "unreadable" }] },
      enrichment: { items_failed: 1 },
    });

    expect(screen.getByText(strings.setup.phaseComplete)).toBeInTheDocument();
    expect(screen.getByText(strings.setup.scanSummary(120))).toBeInTheDocument();
    expect(screen.getByText(strings.setup.issuesSummary(1))).toBeInTheDocument();
    expect(screen.getByText(strings.setup.enrichFailuresSummary(1))).toBeInTheDocument();

    // Continue → step 4 → Finish navigates home.
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    expect(screen.getByText(strings.setup.whoWatches)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.setup.finish }));
    expect(navigateMock).toHaveBeenCalledWith({ to: "/" });
  });

  it("shows Almost done instead of a dead 100% while the pipeline finishes trickplay", async () => {
    detectMock.mockResolvedValue(apiOk(DETECTED));
    createMock.mockResolvedValue(apiOk(LIBRARY));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 120 });
    // The probe drains to 100% — but the pipeline is still running (trickplay
    // publishes no progress), so the UI must say "Almost done", not claim 100%.
    emitScan("probe.batch_progress", { library_id: "lib-1", done: 120, total: 120 });

    expect(screen.getByText(strings.setup.phaseAlmostDone)).toBeInTheDocument();
    expect(screen.queryByText("100%")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.setup.continue })).not.toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 30,
      scan: { files_inserted: 120, issues: [] },
      enrichment: { items_failed: 120 },
    });
    expect(screen.getByText(strings.setup.phaseComplete)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeInTheDocument();
  });

  it("aggregates two libraries into one bar and waits for both to finish", async () => {
    detectMock.mockResolvedValue(
      apiOk([
        { path: "/media/movies", type: "movie", size_bytes: 100, item_count: 3 },
        { path: "/media/tv", type: "tv", size_bytes: 200, item_count: 4 },
      ]),
    );
    createMock.mockResolvedValueOnce(apiOk(LIBRARY));
    createMock.mockResolvedValueOnce(apiOk({ ...LIBRARY, id: "lib-2", name: "tv", type: "tv", path: "/media/tv" }));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    // Both walk in parallel; the bar aggregates their file counts.
    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 100 });
    emitScan("scan.started", { library_id: "lib-2" });
    emitScan("scan.walk_progress", { library_id: "lib-2", files_found: 42 });
    expect(screen.getByText(strings.setup.phaseFinding(142))).toBeInTheDocument();

    // One finishes while the other still runs → "Almost done…".
    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 5,
      scan: { files_inserted: 100, issues: [] },
      enrichment: null,
    });
    expect(screen.getByText(strings.setup.phaseAlmostDone)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.setup.continue })).not.toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-2",
      duration_secs: 8,
      scan: { files_inserted: 42, issues: [] },
      enrichment: null,
    });
    expect(screen.getByText(strings.setup.phaseComplete)).toBeInTheDocument();
    expect(screen.getByText(strings.setup.scanSummary(142))).toBeInTheDocument();
  });

  it("cancels the running scans", async () => {
    detectMock.mockResolvedValue(apiOk(DETECTED));
    createMock.mockResolvedValue(apiOk(LIBRARY));
    scanMock.mockResolvedValue(apiOk({ library_id: "lib-1" }));
    cancelMock.mockResolvedValue({ data: undefined, error: undefined, response: new Response() });

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    fireEvent.click(screen.getByRole("button", { name: strings.setup.cancelScan }));

    await waitFor(() => expect(cancelMock).toHaveBeenCalledWith("lib-1"));
  });
});
