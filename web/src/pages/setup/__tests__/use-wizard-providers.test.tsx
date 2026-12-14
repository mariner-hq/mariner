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
