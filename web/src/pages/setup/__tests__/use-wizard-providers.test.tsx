import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { useWizardProviders } from "../use-wizard-providers";

const mocks = createClientMocks(clientRef.current!);
const settingsListMock = mocks("settings.list.get");
const updateMock = mocks("settings.update.put");

const SETTINGS = {
  editable: [
    {
      key: "providers.tvmaze.enabled",
      value: false,
      source: "default",
      restart_required: false,
      kind: "bool",
      is_set: true,
      section: "providers",
    },
  ],
  read_only: [],
};

beforeEach(() => {
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
  settingsListMock.mockReset();
  settingsListMock.mockResolvedValue(apiOk(SETTINGS));
  updateMock.mockReset();
});

const TMDB_SETTING = {
  key: "providers.tmdb.key",
  value: null,
  source: "env",
  restart_required: false,
  kind: "secret",
  is_set: true,
  section: "providers",
  credential_status: "valid",
};

const TVDB_SETTING = {
  key: "providers.tvdb.key",
  value: null,
  source: "file",
  restart_required: false,
  kind: "secret",
  is_set: true,
  section: "providers",
  credential_status: "rejected",
};

describe("useWizardProviders", () => {
  it("seeds the TVmaze toggle from the server settings snapshot", async () => {
    settingsListMock.mockResolvedValue(
      apiOk({
        ...SETTINGS,
        editable: [{ ...SETTINGS.editable[0], value: true, source: "file" }],
      }),
    );
    const { result } = renderHookWithProvider(() => useWizardProviders());
    await waitFor(() => expect(result.current.tvmazeEnabled).toBe(true));
  });

  it("reads is_set, source, and credential_status for TMDb and TVDb keys", async () => {
    settingsListMock.mockResolvedValue(
      apiOk({
        ...SETTINGS,
        editable: [...SETTINGS.editable, TMDB_SETTING, TVDB_SETTING],
      }),
    );
    const { result } = renderHookWithProvider(() => useWizardProviders());

    await waitFor(() => expect(result.current.providerKeys.tmdb.isSet).toBe(true));
    expect(result.current.providerKeys.tmdb).toEqual({
      isSet: true,
      source: "env",
      credentialStatus: "valid",
    });
    expect(result.current.providerKeys.tvdb).toEqual({
      isSet: true,
      source: "file",
      credentialStatus: "rejected",
    });
    expect(result.current.settingsLoading).toBe(false);
    expect(result.current.settingsError).toBe(false);
  });

  it("reports settings loading until the snapshot resolves", async () => {
    let resolveSettings: ((value: unknown) => void) | undefined;
    const pending = new Promise((resolve) => {
      resolveSettings = resolve;
    });
    settingsListMock.mockReturnValueOnce(pending);
    const { result } = renderHookWithProvider(() => useWizardProviders());

    expect(result.current.settingsLoading).toBe(true);
    expect(result.current.providerKeys.tmdb).toEqual({ isSet: false, source: "default" });

    await act(async () => {
      resolveSettings?.(apiOk({ ...SETTINGS, editable: [...SETTINGS.editable, TMDB_SETTING] }));
      await pending;
    });
    await waitFor(() => expect(result.current.settingsLoading).toBe(false));
    expect(result.current.providerKeys.tmdb.isSet).toBe(true);
  });

  it("reports snapshot errors and recovers when retried", async () => {
    settingsListMock
      .mockRejectedValueOnce({ code: "internal_server_error", message: "boom" })
      .mockResolvedValueOnce(
        apiOk({ ...SETTINGS, editable: [...SETTINGS.editable, TMDB_SETTING] }),
      );
    const { result } = renderHookWithProvider(() => useWizardProviders());

    await waitFor(() => expect(result.current.settingsError).toBe(true));
    expect(result.current.settingsLoading).toBe(false);

    await act(async () => {
      await result.current.retrySettings();
    });
    await waitFor(() => expect(result.current.settingsError).toBe(false));
    expect(result.current.providerKeys.tmdb.isSet).toBe(true);
    expect(settingsListMock).toHaveBeenCalledTimes(2);
  });

  it("keeps the loaded snapshot when a background refetch fails", async () => {
    settingsListMock
      .mockResolvedValueOnce(
        apiOk({ ...SETTINGS, editable: [...SETTINGS.editable, TMDB_SETTING] }),
      )
      .mockRejectedValueOnce({ code: "internal_server_error", message: "boom" });
    const { result } = renderHookWithProvider(() => useWizardProviders());
    await waitFor(() => expect(result.current.providerKeys.tmdb.isSet).toBe(true));
    expect(result.current.settingsLoading).toBe(false);
    expect(result.current.settingsError).toBe(false);

    await act(async () => {
      await result.current.retrySettings();
    });

    expect(result.current.providerKeys.tmdb).toEqual({
      isSet: true,
      source: "env",
      credentialStatus: "valid",
    });
    expect(result.current.settingsLoading).toBe(false);
    expect(result.current.settingsError).toBe(false);
    expect(settingsListMock).toHaveBeenCalledTimes(2);
  });

  it("writes nothing when continuing with empty drafts beside env and file keys", async () => {
    settingsListMock.mockResolvedValue(
      apiOk({
        ...SETTINGS,
        editable: [...SETTINGS.editable, TMDB_SETTING, TVDB_SETTING],
      }),
    );
    const { result } = renderHookWithProvider(() => useWizardProviders());
    await waitFor(() => expect(result.current.providerKeys.tmdb.isSet).toBe(true));

    let ok = false;
    await act(async () => {
      ok = await result.current.saveKeys();
    });
    expect(ok).toBe(true);
    expect(updateMock).not.toHaveBeenCalled();
    expect(result.current.providerKeys.tmdb.source).toBe("env");
    expect(result.current.providerKeys.tvdb.source).toBe("file");
  });

  it("clears only the successfully saved key and reports the failed one", async () => {
    updateMock.mockImplementation(async (key: string) => {
      if (key === "providers.tvdb.key") {
        throw { code: "invalid_credentials", message: "TVDb rejected the key" };
      }
      return apiOk({ key, value: null, source: "db", restart_required: false, applied: true });
    });
    const { result } = renderHookWithProvider(() => useWizardProviders());
    act(() => {
      result.current.setTmdbKey("tmdb-token");
      result.current.setTvdbKey("tvdb-token");
    });

    let ok = true;
    await act(async () => {
      ok = await result.current.saveKeys();
    });
    expect(ok).toBe(false);
    expect(result.current.tmdbKey).toBe("");
    expect(result.current.tvdbKey).toBe("tvdb-token");
    expect(result.current.keyErrors).toEqual({ tvdb: "TVDb rejected the key" });
  });
});
