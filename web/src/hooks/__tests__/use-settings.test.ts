import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { FakeEventSource } from "@/test/mocks/event-source";
import { apiOk } from "@/test/api";
import { useResetSetting, useSettings, useUpdateSetting } from "@/hooks/use-settings";
import { settingKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type SettingsResponse = components["schemas"]["SettingsResponse"];
type SettingAppliedResponse = components["schemas"]["SettingAppliedResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGetMock = mocks("settings.list.get");
const updatePutMock = mocks("settings.update.put");
const deleteMock = mocks("settings.deleteById.delete");

const SETTINGS: SettingsResponse = {
  editable: [
    { key: "server.name", value: "Mariner", source: "db", restart_required: false, kind: "string", is_set: true, section: "general" },
    { key: "auth.session_expiry_hours", value: 168, source: "file", restart_required: false, kind: "u64", is_set: true, section: "session" },
    { key: "log_level", value: "info", source: "default", restart_required: false, kind: "loglevel", is_set: true, section: "logging" },
    { key: "logging.format", value: "text", source: "env", restart_required: true, kind: "logformat", is_set: true, section: "logging" },
  ],
  read_only: [{ key: "server.port", value: 7797 }],
  provider_gateway_pending: false,
};

const APPLIED: SettingAppliedResponse = {
  key: "server.name",
  value: "Films",
  source: "db",
  restart_required: false,
  applied: true,
};

function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  listGetMock.mockReset();
  updatePutMock.mockReset();
  deleteMock.mockReset();
  // `useSettings` subscribes to the SSE feed; jsdom has no EventSource.
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("use-settings hooks", () => {
  it("useSettings returns the settings snapshot", async () => {
    listGetMock.mockResolvedValue(apiOk(SETTINGS));

    const { result } = renderHookWithProvider(() => useSettings());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(SETTINGS);
  });

  it("refetches while a provider gateway rebuild is pending, then stops", async () => {
    listGetMock
      .mockResolvedValueOnce(apiOk({ ...SETTINGS, provider_gateway_pending: true }))
      .mockResolvedValueOnce(apiOk({ ...SETTINGS, provider_gateway_pending: false }));

    const { result } = renderHookWithProvider(() => useSettings());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.provider_gateway_pending).toBe(true);

    await vi.waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(2), { timeout: 2000 });
    await vi.waitFor(() => expect(result.current.data?.provider_gateway_pending).toBe(false));
  });

  it("useSettings surfaces a fetch error", async () => {
    listGetMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    const { result } = renderHookWithProvider(() => useSettings());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("useUpdateSetting puts the key and value and invalidates the list", async () => {
    updatePutMock.mockResolvedValue(apiOk(APPLIED));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useUpdateSetting(), { wrapper: createWrapper(queryClient) });
    const applied = await result.current.mutateAsync({ key: "server.name", value: "Films" });

    expect(updatePutMock).toHaveBeenCalledWith("server.name", { value: "Films" });
    expect(applied).toEqual(APPLIED);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: settingKeys.all });
  });

  it("useUpdateSetting surfaces an API error from the put", async () => {
    updatePutMock.mockResolvedValue({
      data: undefined,
      error: { code: "unprocessable_entity", message: "unknown key" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useUpdateSetting());
    await expect(result.current.mutateAsync({ key: "server.name", value: "Films" })).rejects.toMatchObject({
      code: "unprocessable_entity",
    });

    expect(updatePutMock).toHaveBeenCalledWith("server.name", { value: "Films" });
  });

  it("useResetSetting deletes the key and invalidates the list", async () => {
    deleteMock.mockResolvedValue(apiOk({ ...APPLIED, value: "Mariner" }));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useResetSetting(), { wrapper: createWrapper(queryClient) });
    const applied = await result.current.mutateAsync("server.name");

    expect(deleteMock).toHaveBeenCalledWith("server.name");
    expect(applied.value).toBe("Mariner");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: settingKeys.all });
  });
});
