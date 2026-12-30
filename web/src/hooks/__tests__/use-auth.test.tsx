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
      response: new Response(null, { status: 401 }),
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
  it.each([403, 500, 0])("keeps viewer data on unconfirmed sign-out (%i)", async (status) => {
    const cache = new QueryClient();
    cache.setQueryData(authKeys.me, USER);
    cache.setQueryData(homeKeys.feed, ["private"]);
    if (status) logoutPostMock.mockResolvedValue({ response: new Response(null, { status }) });
    else logoutPostMock.mockRejectedValue(new TypeError("offline"));
    const onSignedOut = vi.fn();
    const { result } = renderHook(() => useLogout(onSignedOut), {
      wrapper: ({ children }) => <QueryClientProvider client={cache}>{children}</QueryClientProvider>,
    });
    await expect(result.current.mutateAsync()).rejects.toThrow();
    expect(onSignedOut).not.toHaveBeenCalled();
    expect(cache.getQueryData(authKeys.me)).toEqual(USER);
    expect(cache.getQueryData(homeKeys.feed)).toEqual(["private"]);
    logoutPostMock.mockResolvedValue({ response: new Response(null, { status: 401 }) });
    await expect(result.current.mutateAsync()).resolves.toBe("expired");
    expect(onSignedOut).toHaveBeenCalledWith("expired");
    expect(cache.getQueryData(homeKeys.feed)).toBeUndefined();
  });

  it("posts the logout endpoint", async () => {
    logoutPostMock.mockResolvedValue({ data: undefined, error: undefined });

    const { result } = renderHook(() => useLogout(vi.fn()), { wrapper });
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
  const status = mocks("auth.registration_status.get");
  it("checks eligibility again after losing the registration response", async () => {
    status.mockResolvedValueOnce({ data: { registration_open: true } })
      .mockResolvedValueOnce({ data: { registration_open: false } });
    registerPostMock.mockRejectedValueOnce(new TypeError("connection lost"));
    const { result } = renderHook(() => ({ discovery: useRegistrationOpen(), registration: useRegister() }), { wrapper });
    await waitFor(() => expect(result.current.discovery.data).toBe(true));
    act(() => result.current.registration.mutate({ username: "admin", password: "password" }));
    await waitFor(() => expect(result.current.discovery.data).toBe(false));
    expect(registerPostMock).toHaveBeenCalledOnce();
  });

  it.each([true, false])("reads eligibility (%s) without submitting credentials", async (open) => {
    status.mockResolvedValue({ data: { registration_open: open } });
    const { result } = renderHook(() => useRegistrationOpen(), { wrapper });
    await waitFor(() => expect(result.current.data).toBe(open));
    expect(registerPostMock).not.toHaveBeenCalled();
  });

  it("keeps outages distinct from closed and retries after recovery", async () => {
    status.mockRejectedValueOnce(new TypeError("offline")).mockResolvedValue({ data: { registration_open: true } });
    const { result } = renderHook(() => useRegistrationOpen(), { wrapper });
    await waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.data).toBeUndefined();
    await act(async () => { await result.current.refetch(); });
    await waitFor(() => expect(result.current.data).toBe(true));
  });
});
