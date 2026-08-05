import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useCurrentUser } from "../src/hooks/use-auth";
import { api } from "../src/lib/api";

vi.mock("../src/lib/api", () => ({
  api: { GET: vi.fn() },
}));

const getMock = vi.mocked(api.GET);

function wrapper({ children }: { children: React.ReactNode }) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

describe("useCurrentUser", () => {
  beforeEach(() => {
    getMock.mockReset();
  });

  it("is loading while the /auth/me request is in flight", async () => {
    let resolve!: (value: unknown) => void;
    getMock.mockReturnValue(new Promise((r) => (resolve = r)));

    const { result } = renderHook(() => useCurrentUser(), { wrapper });
    expect(result.current.isLoading).toBe(true);

    resolve({ data: { id: "u1", username: "alice" }, error: undefined });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(getMock).toHaveBeenCalledWith("/api/v1/auth/me", {});
  });

  it("surfaces a 401 as an error instead of retrying", async () => {
    getMock.mockResolvedValue({ data: undefined, error: { code: "unauthorized", message: "no session" } });

    const { result } = renderHook(() => useCurrentUser(), { wrapper });
    await waitFor(() => expect(result.current.isError).toBe(true));

    // A failed query never retries: /auth/me returns 401 when logged out,
    // which is expected, not transient.
    expect(getMock).toHaveBeenCalledTimes(1);
  });
});
