import { beforeEach, describe, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { useGuestScope } from "@/features/guest/hooks/use-guest";
import { renderHookWithProvider } from "@/test/render-page";

const mocks = createClientMocks(clientRef.current!);
const scopeGetMock = mocks("share.getById.get");

beforeEach(() => {
  scopeGetMock.mockReset();
});

describe("useGuestScope", () => {
  it("resolves the scope and rewrites item artwork onto the guest route", async () => {
    scopeGetMock.mockResolvedValue(
      apiOk({
        scope_type: "item",
        item: { id: "i-1", title: "A Movie", poster_url: "/api/v1/items/i-1/images/poster" },
        library: null,
        libraries: null,
        expires_at: null,
      }),
    );

    const { result } = renderHookWithProvider(() => useGuestScope("tok-1"));

    await waitFor(() => expect(result.current.status).toBe("success"));
    expect(result.current.data?.item?.poster_url).toBe(
      "/api/v1/share/tok-1/items/i-1/images/poster",
    );
  });
});
