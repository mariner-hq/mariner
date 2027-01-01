import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { FakeEventSource } from "@/test/mocks/event-source";
import { useRevokeSession, useSessions } from "@/hooks/use-sessions";
import { apiOk } from "@/test/api";
import type { components } from "@/types/api";

type SessionResponse = components["schemas"]["SessionResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const sessionsMock = mocks("sessions.page.get");
const revokeMock = mocks("sessions.deleteById.delete");

const SESSIONS: SessionResponse[] = [
  {
    id: "sess-1",
    user_id: "user-1",
    username: "admin",
    display_name: "Admin",
    last_seen_at: 1_700_000_000,
    created_at: 1_700_000_000,
    expires_at: 1_800_000_000,
    is_current: true,
  },
  {
    id: "sess-2",
    user_id: "user-2",
    username: "guest",
    display_name: null,
    last_seen_at: 1_700_000_100,
    created_at: 1_700_000_100,
    expires_at: 1_700_000_500,
    is_current: false,
  },
];

beforeEach(() => {
  sessionsMock.mockReset();
  revokeMock.mockReset();
  // `useSessions` subscribes to the SSE feed; jsdom has no EventSource.
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("use-sessions hooks", () => {
  it("useSessions returns a session page from the API", async () => {
    sessionsMock.mockResolvedValue(apiOk({ items: SESSIONS, offset: 0, limit: 20, has_more: false }));

    const { result } = renderHookWithProvider(() => useSessions());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data?.items).toEqual(SESSIONS);
  });

  it("useSessions surfaces an API error with no data", async () => {
    sessionsMock.mockRejectedValue({ code: "forbidden", message: "Admin only" });

    const { result } = renderHookWithProvider(() => useSessions());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("useRevokeSession surfaces a failed revoke as an error", async () => {
    revokeMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "session not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useRevokeSession());
    await expect(result.current.mutateAsync("sess-1")).rejects.toMatchObject({ code: "not_found" });

    expect(revokeMock).toHaveBeenCalledWith("sess-1");
  });

  it("useRevokeSession revokes the session by id and refetches the list", async () => {
    sessionsMock.mockResolvedValue(apiOk({ items: SESSIONS, offset: 0, limit: 20, has_more: false }));
    revokeMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      sessions: useSessions(),
      revoke: useRevokeSession(),
    }));
    await vi.waitFor(() => expect(result.current.sessions.isSuccess).toBe(true));
    const calls = sessionsMock.mock.calls.length;

    await result.current.revoke.mutateAsync("sess-1");

    expect(revokeMock).toHaveBeenCalledWith("sess-1");
    await vi.waitFor(() => expect(sessionsMock.mock.calls.length).toBeGreaterThan(calls));
  });
});
