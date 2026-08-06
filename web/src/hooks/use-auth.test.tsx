import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useCurrentUser } from "@/hooks/use-auth";
import { client } from "@/lib/client";

vi.mock("@/lib/client", () => ({
  client: {
    auth: {
      me: { get: vi.fn() },
      login: { post: vi.fn() },
      logout: { post: vi.fn() },
    },
  },
}));

// These tests exercise the real client path — demo mode is off.
vi.mock("@/lib/demo-mode", () => ({ DEMO_MODE: false }));

const meGetMock = vi.mocked(client.auth.me.get);
type MeGetResult = Awaited<ReturnType<typeof client.auth.me.get>>;

function wrapper({ children }: { children: React.ReactNode }) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

describe("useCurrentUser", () => {
  beforeEach(() => {
    meGetMock.mockReset();
  });

  it("is loading while the /auth/me request is in flight", async () => {
    let resolve!: (value: MeGetResult) => void;
    meGetMock.mockReturnValue(new Promise<MeGetResult>((r) => (resolve = r)));

    const { result } = renderHook(() => useCurrentUser(), { wrapper });
    expect(result.current.isLoading).toBe(true);

    resolve({
      data: { id: "u1", username: "alice", display_name: undefined },
      error: undefined,
    } as unknown as MeGetResult);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(meGetMock).toHaveBeenCalledOnce();
  });

  it("surfaces a 401 as an error instead of retrying", async () => {
    meGetMock.mockResolvedValue({
      data: undefined,
      error: { code: "unauthorized", message: "no session" },
    } as unknown as MeGetResult);

    const { result } = renderHook(() => useCurrentUser(), { wrapper });
    await waitFor(() => expect(result.current.isError).toBe(true));

    // A failed query never retries: /auth/me returns 401 when logged out,
    // which is expected, not transient.
    expect(meGetMock).toHaveBeenCalledTimes(1);
  });
});
