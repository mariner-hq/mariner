import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import {
  useMergeDevice,
  useOwnDevices,
  useRenameDevice,
  useRevokeDevice,
} from "@/features/profile/hooks/use-devices";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const ownGet = mocks("me.devices.get");
const rename = mocks("me.devices.patch.patch");
const revoke = mocks("me.devices.revoke.post");
const merge = mocks("me.devices.merge.post");

const DEVICE = {
  id: "d-1",
  user_id: "u-1",
  kind: "web",
  label: "Chrome on macOS",
  name: null,
  platform: "macOS",
  browser: "Chrome",
  model: null,
  first_seen_at: 1,
  last_seen_at: 2,
  session_count: 1,
  active_session_count: 1,
};

beforeEach(() => {
  for (const mock of [ownGet, rename, revoke, merge]) mock.mockReset();
});

describe("use-devices", () => {
  it("lists the caller's devices", async () => {
    ownGet.mockResolvedValue(apiOk([DEVICE]));
    const { result } = renderHookWithProvider(() => useOwnDevices());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([DEVICE]);
  });

  it("renames a device", async () => {
    rename.mockResolvedValue(apiOk(undefined));
    const { result } = renderHookWithProvider(() => useRenameDevice());
    result.current.mutate({ id: "d-1", name: "iPad" });
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(rename).toHaveBeenCalledWith("d-1", { name: "iPad" });
  });

  it("revokes a device", async () => {
    revoke.mockResolvedValue(apiOk(undefined));
    const { result } = renderHookWithProvider(() => useRevokeDevice());
    result.current.mutate("d-1");
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(revoke).toHaveBeenCalledWith("d-1");
  });

  it("merges a device into another", async () => {
    merge.mockResolvedValue(apiOk(undefined));
    const { result } = renderHookWithProvider(() => useMergeDevice());
    result.current.mutate({ id: "d-1", targetId: "d-2" });
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(merge).toHaveBeenCalledWith("d-1", { target_id: "d-2" });
  });
});
