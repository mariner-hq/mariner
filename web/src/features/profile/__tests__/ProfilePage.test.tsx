import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { assignDocument } from "@/lib/navigation";
import type * as Navigation from "@/lib/navigation";
import type * as AuthHooks from "@/hooks/use-auth";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { authSession } from "@/test/mocks/auth";
import { useCurrentUser } from "@/hooks/use-auth";
import { ProfilePage } from "@/features/profile/ProfilePage";
import { strings } from "@/lib/strings";
import { homeKeys } from "@/lib/query-keys";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/navigation", async (importOriginal) => ({
  ...await importOriginal<typeof Navigation>(),
  assignDocument: vi.fn(),
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
vi.mock("@/hooks/use-auth", async (importOriginal) => ({
  ...await importOriginal<typeof AuthHooks>(),
  useCurrentUser: vi.fn(),
}));

const mocks = createClientMocksFromRef(clientRef);
const prefsGet = mocks("me.preferences.get");
const statsGet = mocks("me.stats.get");
const devicesGet = mocks("me.devices.get");
const themesGet = mocks("theme.themes.get");
const themePut = mocks("me.theme.put");
const prefPut = mocks("me.preferences.update.put");
const prefDelete = mocks("me.preferences.deleteById.delete");

const PREFS = {
  preferences: [
    { key: "interface.language", value: "", source: "default", kind: "language", section: "interface" },
    { key: "playback.preferred_audio_language", value: "", source: "default", kind: "language", section: "playback" },
    { key: "playback.autoplay_next", value: true, source: "default", kind: "bool", section: "playback" },
    { key: "playback.next_up_wait", value: 10, source: "default", kind: "int", section: "playback", min: 0, max: 30 },
    { key: "playback.save_percent", value: 5, source: "default", kind: "int", section: "playback", min: 0, max: 25 },
    { key: "playback.completion_percent", value: 95, source: "default", kind: "int", section: "playback", min: 75, max: 99 },
    { key: "playback.resume_behaviour", value: "ask", source: "default", kind: "oneof", section: "playback", options: ["ask", "resume", "restart"] },
    { key: "playback.default_volume", value: 70, source: "default", kind: "percent", section: "playback" },
    { key: "playback.on_finish", value: "stay", source: "default", kind: "oneof", section: "playback", options: ["stay", "home", "details"] },
    { key: "playback.future_key", value: "x", source: "default", kind: "mystery", section: "playback" },
    { key: "subtitles.default_mode", value: "always", source: "default", kind: "oneof", section: "subtitles", options: ["off", "always", "foreign_audio"] },
    { key: "subtitles.preferred_language", value: "", source: "default", kind: "language", section: "subtitles" },
    { key: "subtitles.prefer_forced", value: false, source: "default", kind: "bool", section: "subtitles" },
  ],
};

beforeEach(() => {
  vi.mocked(assignDocument).mockClear();
  mocks("me.sessions.delete").mockReset();
  prefsGet.mockReset();
  statsGet.mockReset();
  devicesGet.mockReset();
  themesGet.mockReset();
  themePut.mockReset();
  prefPut.mockReset();
  prefDelete.mockReset();
  themesGet.mockResolvedValue(
    apiOk([
      {
        id: "mariner-light",
        name: "Mariner Light",
        description: null,
        source: "builtin",
        active: true,
      },
    ]),
  );
  vi.mocked(useCurrentUser).mockReturnValue(
    authSession({ username: "alice", display_name: "Alice", kind: "kid" }) as never,
  );
  prefsGet.mockResolvedValue(apiOk(PREFS));
  statsGet.mockResolvedValue(
    apiOk({ total_watched_seconds: 0, total_completed_items: 0, monthly: [] }),
  );
  devicesGet.mockResolvedValue(apiOk([]));
});

describe("ProfilePage", () => {
  it.each(["first", "last"])("keeps the other threshold when the minimum save fails %s", async (order) => {
    let fail = () => {};
    let succeed = () => {};
    const minimum = new Promise<never>((_, reject) => {
      fail = () => reject(new Error("save failed"));
    });
    const completion = new Promise<unknown>((resolve) => {
      succeed = () => resolve(apiOk({ key: "playback.completion_percent", value: 88, source: "profile", applied: true }));
    });
    prefPut.mockReturnValueOnce(minimum).mockReturnValueOnce(completion);
    const { queryClient } = renderWithProvider(<ProfilePage />);
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const start = "Start saving progress at";
    const end = "Mark as watched at";
    fireEvent.change(await screen.findByRole("slider", { name: start }), { target: { value: "12" } });
    await waitFor(() => expect(prefPut).toHaveBeenCalledWith("playback.save_percent", { value: 12 }));
    fireEvent.change(screen.getByRole("slider", { name: end }), { target: { value: "88" } });
    await waitFor(() => expect(prefPut).toHaveBeenCalledWith("playback.completion_percent", { value: 88 }));
    expect(invalidate).not.toHaveBeenCalledWith(expect.objectContaining({ queryKey: homeKeys.feed }));
    if (order === "first") {
      fail();
      await waitFor(() => expect(screen.getByRole("slider", { name: start })).toHaveValue("5"));
      succeed();
    } else {
      succeed();
      await waitFor(() => expect(screen.getByRole("slider", { name: end })).toBeEnabled());
      fail();
    }
    await waitFor(() => expect(screen.getByRole("slider", { name: start })).toHaveValue("5"));
    await waitFor(() => expect(screen.getByRole("slider", { name: end })).toBeEnabled());
    expect.soft(screen.getByRole("slider", { name: end })).toHaveValue("88");
    expect.soft(screen.queryByText(strings.profile.preferences.saveError)).toBeInTheDocument();
    expect(invalidate).toHaveBeenCalledWith({ queryKey: homeKeys.feed, refetchType: "active" });
  });

  it("links to TV approval and confirms sign-out on all devices", async () => {
    const revoke = mocks("me.sessions.delete").mockResolvedValue(apiOk(undefined));
    renderWithProvider(<ProfilePage />);
    expect(await screen.findByRole("link", { name: strings.connect.title })).toHaveAttribute("href", "/connect");
    fireEvent.click(screen.getByText(strings.connect.everywhere));
    expect(revoke).not.toHaveBeenCalled();
    const dialog = within(await screen.findByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: strings.connect.everywhere }));
    await waitFor(() => expect(assignDocument).toHaveBeenCalledWith("/login"));
    expect(revoke).toHaveBeenCalledExactlyOnceWith({ "X-Mariner-Expected-User": "u1" });
  });

  it("requires a fresh confirmation if another tab changes accounts", async () => {
    const revoke = mocks("me.sessions.delete").mockResolvedValue({
      error: { code: "conflict", message: "Account changed" },
    });
    renderWithProvider(<ProfilePage />);
    fireEvent.click(await screen.findByText(strings.connect.everywhere));
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.getByText(/@alice/)).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: strings.connect.everywhere }));
    await screen.findByText(strings.connect.changed);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText(strings.connect.everywhere)).toBeDisabled();
    expect(revoke).toHaveBeenCalledOnce();
    expect(assignDocument).not.toHaveBeenCalled();
  });

  it("renders every registered preference, including an unlabelled one", async () => {
    renderWithProvider(<ProfilePage />);

    expect(await screen.findByText("Autoplay next episode")).toBeInTheDocument();
    expect(screen.getByText("Default volume")).toBeInTheDocument();
    expect(screen.getByText("When a title finishes")).toBeInTheDocument();
    expect(screen.getByText("Prefer forced subtitles")).toBeInTheDocument();
    // A new backend key is shown raw — never dropped.
    expect(screen.getByText("playback.future_key")).toBeInTheDocument();
  });

  it("uses the profile bounds and percentage units for both thresholds", async () => {
    renderWithProvider(<ProfilePage />);
    for (const [name, min, max, value] of [
      ["Start saving progress at", "0", "25", "5"],
      ["Mark as watched at", "75", "99", "95"],
    ]) {
      const control = await screen.findByRole("slider", { name });
      expect(control).toHaveAttribute("min", min);
      expect(control).toHaveAttribute("max", max);
      expect(screen.getByText(`${value}%`)).toBeInTheDocument();
    }
  });

  it("disables the next-episode wait control while autoplay is off", async () => {
    prefsGet.mockResolvedValue(
      apiOk({
        preferences: [
          { key: "playback.autoplay_next", value: false, source: "profile", kind: "bool", section: "playback" },
          { key: "playback.next_up_wait", value: 10, source: "profile", kind: "int", section: "playback", min: 0, max: 30 },
        ],
      }),
    );
    renderWithProvider(<ProfilePage />);

    const wait = await screen.findByRole("slider", {
      name: strings.profile.preferences.labels["playback.next_up_wait"],
    });
    expect(wait).toBeDisabled();
  });

  it("leaves the next-episode wait control enabled while autoplay is on", async () => {
    renderWithProvider(<ProfilePage />);

    const wait = await screen.findByRole("slider", {
      name: strings.profile.preferences.labels["playback.next_up_wait"],
    });
    expect(wait).toBeEnabled();
  });

  it("selects a per-user theme from the catalog", async () => {
    themePut.mockResolvedValue(
      apiOk({
        id: "p1",
        display_name: "Alice",
        kind: "kid",
        theme_id: "mariner-light",
        avatar_key: null,
        max_content_rating: null,
        created_at: 0,
        updated_at: 0,
      }),
    );
    const originalLocation = window.location;
    const reloadMock = vi.fn();
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { reload: reloadMock },
    });
    try {
      renderWithProvider(<ProfilePage />);

      const systemDefault = await screen.findByRole("radio", {
        name: strings.profile.appearance.systemDefault,
      });
      expect(systemDefault).toBeChecked();

      fireEvent.click(screen.getByRole("radio", { name: "Mariner Light" }));

      await waitFor(() =>
        expect(themePut).toHaveBeenCalledWith({ theme_id: "mariner-light" }),
      );
      await waitFor(() => expect(reloadMock).toHaveBeenCalled());
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });

  it("falls back to System default when the saved theme was deleted", async () => {
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({ username: "alice", display_name: "Alice", theme_id: "deleted" }) as never,
    );
    renderWithProvider(<ProfilePage />);

    const systemDefault = await screen.findByRole("radio", {
      name: strings.profile.appearance.systemDefault,
    });
    expect(systemDefault).toBeChecked();
  });

  it("explains when theming is disabled by an administrator", async () => {
    window.__MARINER_THEME_ENGINE__ = false;
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({
        username: "alice",
        display_name: "Alice",
        theme_id: "mariner-light",
      }) as never,
    );
    try {
      renderWithProvider(<ProfilePage />);
      expect(
        await screen.findByText(/Mariner Light is saved, but it won't apply/),
      ).toBeInTheDocument();
    } finally {
      delete window.__MARINER_THEME_ENGINE__;
    }
  });

  it("saves a theme without reloading when the engine is disabled", async () => {
    window.__MARINER_THEME_ENGINE__ = false;
    themesGet.mockResolvedValue(
      apiOk([
        { id: "mariner-light", name: "Mariner Light", description: null, source: "builtin", active: true },
        { id: "paper", name: "Paper", description: null, source: "builtin", active: false },
      ]),
    );
    themePut.mockResolvedValue(
      apiOk({
        id: "p1",
        display_name: "Alice",
        kind: "kid",
        theme_id: "paper",
        avatar_key: null,
        max_content_rating: null,
        created_at: 0,
        updated_at: 0,
      }),
    );
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({
        username: "alice",
        display_name: "Alice",
        theme_id: "mariner-light",
      }) as never,
    );
    const originalLocation = window.location;
    const reloadMock = vi.fn();
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { reload: reloadMock },
    });
    try {
      renderWithProvider(<ProfilePage />);
      fireEvent.click(await screen.findByRole("radio", { name: "Paper" }));

      await waitFor(() => expect(themePut).toHaveBeenCalledWith({ theme_id: "paper" }));
      expect(reloadMock).not.toHaveBeenCalled();
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
      delete window.__MARINER_THEME_ENGINE__;
    }
  });

  it("shows the persona and the admin-managed note", async () => {
    renderWithProvider(<ProfilePage />);

    expect(await screen.findByRole("heading", { name: "Alice" })).toBeInTheDocument();
    expect(screen.getByText(strings.profile.kinds.kid)).toBeInTheDocument();
    expect(screen.getByText(strings.profile.managed.kindNote)).toBeInTheDocument();
  });

  it("offers source default and saves the audio language independently of UI locales", async () => {
    const key = "playback.preferred_audio_language";
    prefPut.mockResolvedValue(apiOk({ key, value: "ja", source: "profile", applied: true }));
    renderWithProvider(<ProfilePage />);
    const select = await screen.findByRole("combobox", { name: strings.profile.preferences.labels[key] });
    expect(select).toHaveDisplayValue(strings.profile.languages.sourceDefault);
    fireEvent.change(select, { target: { value: "ja" } });
    await waitFor(() => expect(prefPut).toHaveBeenCalledWith(key, { value: "ja" }));
  });

  it("offers Match my device and the shipped locale names for interface language", async () => {
    const originalLocation = window.location;
    const reloadMock = vi.fn();
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { reload: reloadMock },
    });
    prefPut.mockResolvedValue(
      apiOk({ key: "interface.language", value: "fr", source: "profile", applied: true }),
    );
    try {
      renderWithProvider(<ProfilePage />);

      const trigger = await screen.findByRole("button", {
        name: strings.profile.preferences.labels["interface.language"],
      });
      expect(trigger).toHaveTextContent(strings.profile.preferences.matchDevice);
      fireEvent.click(trigger);

      const menu = screen.getByRole("menu");
      expect(
        screen.getByRole("menuitemcheckbox", { name: strings.profile.preferences.matchDevice }),
      ).toHaveAttribute("aria-checked", "true");
      for (const name of ["English", "Français", "Deutsch", "العربية", "Español", "Português"]) {
        expect(screen.getByRole("menuitemcheckbox", { name })).toBeInTheDocument();
      }

      // Arrow keys move focus through the menu without committing or reloading.
      fireEvent.keyDown(menu, { key: "ArrowDown" });
      expect(document.activeElement).toHaveTextContent("English");
      fireEvent.keyDown(menu, { key: "ArrowDown" });
      expect(document.activeElement).toHaveTextContent("Français");
      expect(prefPut).not.toHaveBeenCalled();
      expect(reloadMock).not.toHaveBeenCalled();

      // Activating the focused item (Enter/Space on a native button) commits once.
      fireEvent.click(document.activeElement as HTMLElement);
      await waitFor(() =>
        expect(prefPut).toHaveBeenCalledWith("interface.language", { value: "fr" }),
      );
      await waitFor(() => expect(reloadMock).toHaveBeenCalled());
      expect(prefPut).toHaveBeenCalledTimes(1);
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });

  it("removes the interface-language override when Match my device is chosen", async () => {
    prefsGet.mockResolvedValue(
      apiOk({
        preferences: [
          {
            key: "interface.language",
            value: "fr",
            source: "profile",
            kind: "language",
            section: "interface",
          },
        ],
      }),
    );
    prefDelete.mockResolvedValue(
      apiOk({ key: "interface.language", value: "", source: "default", applied: true }),
    );
    const originalLocation = window.location;
    const reloadMock = vi.fn();
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { reload: reloadMock },
    });
    try {
      renderWithProvider(<ProfilePage />);

      const trigger = await screen.findByRole("button", {
        name: strings.profile.preferences.labels["interface.language"],
      });
      expect(trigger).toHaveTextContent("Français");
      fireEvent.click(trigger);
      fireEvent.click(
        screen.getByRole("menuitemcheckbox", { name: strings.profile.preferences.matchDevice }),
      );
      await waitFor(() =>
        expect(prefDelete).toHaveBeenCalledWith("interface.language"),
      );
      await waitFor(() => expect(reloadMock).toHaveBeenCalled());
      expect(prefPut).not.toHaveBeenCalled();
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });

  it("exposes the security section", async () => {
    renderWithProvider(<ProfilePage />);

    expect(await screen.findByText(strings.profile.password.title)).toBeInTheDocument();
    expect(await screen.findByText(strings.profile.devices.empty)).toBeInTheDocument();
  });
});
