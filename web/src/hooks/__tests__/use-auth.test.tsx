import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useCurrentUser, useLogin, useLogout, useRegister, useRegistrationOpen } from "@/hooks/use-auth";
import type { components } from "@/types/api";
import { authKeys, homeKeys, itemKeys } from "@/lib/query-keys";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const meGetMock = mocks("auth.me.get");
const loginPostMock = mocks("auth.login.post");
const logoutPostMock = mocks("auth.logout.post");
const registerPostMock = mocks("auth.register.post");

type ApiResult<T> = { data?: T; error?: { code: string; message: string } };
type MeGetResult = ApiResult<components["schemas"]["UserResponse"]>;

const USER = {
  id: "u1",
  username: "alice",
  display_name: undefined,
  is_admin: true,
  profile: {
    id: "p1",
    display_name: "alice",
    kind: "standard",
    avatar_key: null,
    max_content_rating: null,
    created_at: 0,
    updated_at: 0,
  },
  created_at: 0,
  updated_at: 0,
};

function wrapper({ children }: { children: React.ReactNode }) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

beforeEach(() => {
  meGetMock.mockReset();
  loginPostMock.mockReset();
  logoutPostMock.mockReset();
  registerPostMock.mockReset();
});

describe("useCurrentUser", () => {
  it("drops cached playback and home results when another tab switches accounts", async () => {
    const cache = new QueryClient();
    cache.setQueryData(authKeys.me, USER);
    cache.setQueryData(itemKeys.continueWatching, ["previous"]);
    cache.setQueryData(homeKeys.feed, ["previous"]);
    meGetMock.mockResolvedValue({ data: { ...USER, id: "another" } });
    const { result } = renderHook(() => useCurrentUser(), {
      wrapper: ({ children }) => <QueryClientProvider client={cache}>{children}</QueryClientProvider>,
    });
    await waitFor(() => expect(result.current.data?.id).toBe("another"));
    expect(cache.getQueryData(itemKeys.continueWatching)).toBeUndefined();
    expect(cache.getQueryData(homeKeys.feed)).toBeUndefined();
  });

  it("is loading while the /auth/me request is in flight", async () => {
    let resolve!: (value: MeGetResult) => void;
    meGetMock.mockReturnValue(new Promise<MeGetResult>((r) => (resolve = r)));

    const { result } = renderHook(() => useCurrentUser(), { wrapper });
    expect(result.current.isLoading).toBe(true);

    resolve({
      data: USER,
      error: undefined,
    });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(meGetMock).toHaveBeenCalledOnce();
  });

  it("surfaces a 401 as an error instead of retrying", async () => {
    meGetMock.mockResolvedValue({
      data: undefined,
      error: { code: "unauthorized", message: "no session" },
    });

    const { result } = renderHook(() => useCurrentUser(), { wrapper });
    await waitFor(() => expect(result.current.isError).toBe(true));

    // A failed query never retries: /auth/me returns 401 when logged out,
    // which is expected, not transient.
    expect(meGetMock).toHaveBeenCalledTimes(1);
  });
});

describe("useLogin", () => {
  it("posts credentials and resolves the returned user", async () => {
    loginPostMock.mockResolvedValue({ data: { user: USER }, error: undefined });

    const { result } = renderHook(() => useLogin(), { wrapper });
    act(() => result.current.mutate({ username: "alice", password: "secret" }));

    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(loginPostMock).toHaveBeenCalledWith({ username: "alice", password: "secret" });
    expect(result.current.data).toEqual(USER);
  });
});

describe("useLogout", () => {
  it("posts the logout endpoint", async () => {
    logoutPostMock.mockResolvedValue({ data: undefined, error: undefined });

    const { result } = renderHook(() => useLogout(), { wrapper });
    act(() => result.current.mutate());

    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(logoutPostMock).toHaveBeenCalledOnce();
  });
});

describe("useRegister", () => {
  it("posts the registration and resolves the returned user", async () => {
    registerPostMock.mockResolvedValue({ data: { user: USER }, error: undefined });

    const { result } = renderHook(() => useRegister(), { wrapper });
    act(() => result.current.mutate({ username: "alice", password: "secret", display_name: "Alice" }));

    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(registerPostMock).toHaveBeenCalledWith({ username: "alice", password: "secret", display_name: "Alice" });
    expect(result.current.data).toEqual(USER);
  });
});

describe("useRegistrationOpen", () => {
  it("probes with an invalid payload and resolves false when registration is closed (403)", async () => {
    registerPostMock.mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "registration is closed" },
    });

    const { result } = renderHook(() => useRegistrationOpen(), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toBe(false);
    expect(registerPostMock).toHaveBeenCalledWith({ username: "probe", password: "x" });
  });

  it("resolves true when registration is still open (422 validation error)", async () => {
    registerPostMock.mockResolvedValue({
      data: undefined,
      error: { code: "unprocessable_entity", message: "password: password must be at least 8 characters" },
    });

    const { result } = renderHook(() => useRegistrationOpen(), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toBe(true);
  });

  it("resolves closed when the server is unreachable, so login still renders", async () => {
    registerPostMock.mockRejectedValue(new TypeError("network down"));

    const { result } = renderHook(() => useRegistrationOpen(), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toBe(false);
  });
});
