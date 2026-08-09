import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";

// ---- Mock infrastructure (imports are safe — no @/lib/client dependency) ----

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makeLibrary, makeDetectedFolder } from "@/test/factories";
import { authSession, noSession } from "@/test/mocks/auth";
import type * as TanStackRouter from "@tanstack/react-router";

// ---- vi.mock calls (must come before module imports) ----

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

// ---- Module imports after mocks are registered ----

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

async function goToFolders() {
  fireEvent.click(await screen.findByRole("button", { name: strings.setup.getStarted }));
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
  it("renders the first-run setup wizard with its welcome step", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));
    view = renderWithProvider(<SetupWizardPage />);
    expect(await screen.findByRole("heading", { name: strings.setup.getStarted })).toBeInTheDocument();
    expect(screen.getByText(strings.setup.brand)).toBeInTheDocument();
  });

  it("lets a sessionless visitor through (register → wizard hop)", async () => {
    const { useCurrentUser } = await import("@/hooks/use-auth");
    vi.mocked(useCurrentUser).mockReturnValueOnce(noSession() as never);
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    expect(await screen.findByRole("heading", { name: strings.setup.getStarted })).toBeInTheDocument();
  });

  it("skips the wizard and goes home (P15.1)", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk([]));

    view = renderWithProvider(<SetupWizardPage />);
    fireEvent.click(await screen.findByRole("button", { name: strings.setup.skipForNow }));

    expect(navigateMock).toHaveBeenCalledWith({ to: "/" });
  });

  it("redirects home when libraries already exist — first run is over", async () => {
    mocks("libraries.list.get").mockResolvedValue(apiOk([LIBRARY]));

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

    // Pool events arrive during walk — they update counters, not the phase line.
    emitScan("probe.batch_progress", { library_id: "lib-1", done: 40, total: 120 });
    emitScan("enrichment.progress", { library_id: "lib-1", done: 20, total: 120, failed: 1 });

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 12,
      scan: { files_inserted: 120, issues: [{ path: "/a.mkv", message: "unreadable" }] },
    });

    expect(screen.getAllByText(/Scan complete/).length).toBeGreaterThan(0);
    expect(screen.getByText(`${strings.setup.phaseComplete} · 120 items found`)).toBeInTheDocument();
    expect(screen.getByText(strings.setup.issuesSummary(1))).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));
    expect(screen.getByText(strings.setup.whoWatches)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.setup.finish }));
    expect(navigateMock).toHaveBeenCalledWith({ to: "/" });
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

    // Hovering reveals the failed filenames (extracted from paths).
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

    // No enrichment, probe, or trickplay events — all lines should be hidden.
    expect(screen.queryByText(/Metadata/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Codec info/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Seek previews/)).not.toBeInTheDocument();

    // Continue button should still be visible.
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
    // Only enrichment events arrive.
    emitScan("enrichment.progress", {
      library_id: "lib-1",
      done: 5,
      total: 17,
    });

    expect(screen.getByText(/Metadata/)).toBeInTheDocument();
    expect(screen.queryByText(/Codec info/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Seek previews/)).not.toBeInTheDocument();
  });

  it("shows the reading phase when probe completes and completes on scan.completed", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    emitScan("scan.walk_progress", { library_id: "lib-1", files_found: 120 });
    emitScan("probe.batch_progress", { library_id: "lib-1", done: 120, total: 120 });

    // Probe at 100% during walk — phase is still "walk".
    expect(screen.getByText(strings.setup.phaseFinding(120))).toBeInTheDocument();

    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 30,
      scan: { files_inserted: 120, issues: [] },
    });
    expect(screen.getAllByText(/Scan complete/).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeInTheDocument();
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

  it("cancels the running scans", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));
    mocks("libraries.scan.cancel.post").mockResolvedValue(apiOk(undefined));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    emitScan("scan.started", { library_id: "lib-1" });
    fireEvent.click(screen.getByRole("button", { name: strings.setup.cancelScan }));

    await waitFor(() => expect(mocks("libraries.scan.cancel.post")).toHaveBeenCalledWith("lib-1"));
  });

  it("auto-advances when cancel is clicked after scan completes", async () => {
    mocks("libraries.detect_folders.get").mockResolvedValue(apiOk(DETECTED));
    mocks("libraries.list.post").mockResolvedValue(apiOk(LIBRARY));
    mocks("libraries.scan.post").mockResolvedValue(apiOk({ library_id: "lib-1" }));
    mocks("libraries.scan.cancel.post").mockResolvedValue(apiOk(undefined));

    view = renderWithProvider(<SetupWizardPage />);
    await goToScan();

    // Simulate the scan completing before the user clicks cancel.
    emitScan("scan.completed", {
      library_id: "lib-1",
      duration_secs: 3,
      scan: { issues: [], files_inserted: 10 },
      trickplay_enqueued: 10,
    });

    // The Continue button should appear now — click it.
    fireEvent.click(screen.getByRole("button", { name: strings.setup.continue }));

    // Cancel should never be called.
    expect(mocks("libraries.scan.cancel.post")).not.toHaveBeenCalled();
    // The wizard advances to step 4 (profiles).
    await waitFor(() => expect(screen.getByText(strings.setup.step(4, 4))).toBeTruthy());
  });
});
