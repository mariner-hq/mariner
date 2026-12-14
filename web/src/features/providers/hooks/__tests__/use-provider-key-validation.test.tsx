import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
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

import { useProviderKeyValidation } from "../use-provider-key-validation";

const mocks = createClientMocks(clientRef.current!);
const validateMock = mocks("settings.providers.validate.post");

type ValidateResponse =
  | { data: { status: string }; error: undefined; response: Response }
  | { data: undefined; error: { code: string; message: string }; response: Response };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  validateMock.mockReset();
});

describe("useProviderKeyValidation", () => {
  it("ignores a stale response after reset", async () => {
    const pending = deferred<ValidateResponse>();
    validateMock.mockReturnValueOnce(pending.promise);
    const { result } = renderHookWithProvider(() => useProviderKeyValidation());

    let request!: Promise<void>;
    act(() => {
      request = result.current.testKey("tmdb", "old-key");
    });
    expect(result.current.states.tmdb).toEqual({ status: "testing" });
    act(() => result.current.reset("tmdb"));
    expect(result.current.states.tmdb).toEqual({ status: "idle" });

    await act(async () => {
      pending.resolve(apiOk({ status: "valid" }));
      await request;
    });
    expect(result.current.states.tmdb).toEqual({ status: "idle" });
  });

  it("keeps the newest response when overlapping tests resolve out of order", async () => {
    const first = deferred<ValidateResponse>();
    validateMock.mockReturnValueOnce(first.promise);
    validateMock.mockResolvedValueOnce(apiOk({ status: "valid" }));
    const { result } = renderHookWithProvider(() => useProviderKeyValidation());

    let slow!: Promise<void>;
    act(() => {
      slow = result.current.testKey("tmdb", "key-a");
    });
    await act(async () => {
      await result.current.testKey("tmdb", "key-b");
    });
    await waitFor(() => expect(result.current.states.tmdb).toEqual({ status: "valid" }));

    await act(async () => {
      first.resolve({
        data: undefined,
        error: { code: "invalid_credentials", message: "rejected" },
        response: new Response(),
      });
      await slow;
    });
    expect(result.current.states.tmdb).toEqual({ status: "valid" });
  });
});
