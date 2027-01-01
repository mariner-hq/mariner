import { describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { act, waitFor } from "@testing-library/react";
import { useSetupDestination, useCompleteSetup, useSetupStatus } from "@/hooks/use-setup";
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
const mocks = createClientMocksFromRef(clientRef);

describe("useSetupDestination", () => {
  it.each([
    { completed: true, libraries: false, destination: "/" },
    { completed: false, libraries: true, destination: "/" },
    { completed: false, libraries: false, destination: "/setup" },
  ])("routes an administrator to $destination (completed: $completed)", async ({ completed, libraries, destination }) => {
    mocks("admin.setup.get").mockResolvedValue(apiOk({ setup_completed: completed, has_libraries: libraries }));
    const { result } = renderHookWithProvider(() => useSetupDestination());
    await expect(result.current()).resolves.toBe(destination);
    expect(mocks("libraries.list.get")).not.toHaveBeenCalled();
  });

  it("allows login to finish when setup status is unavailable", async () => {
    mocks("admin.setup.get").mockRejectedValueOnce(new Error("offline"));
    const { result } = renderHookWithProvider(() => useSetupDestination());
    await expect(result.current()).resolves.toBe("/");
  });
});

it("ignores a stale status response after completion", async () => {
  let resolve: (value: unknown) => void;
  const stale = new Promise<unknown>((done) => { resolve = done; });
  const incomplete = apiOk({ setup_completed: false, has_libraries: false });
  mocks("admin.setup.get").mockResolvedValueOnce(incomplete).mockReturnValueOnce(stale);
  mocks("admin.setup.put").mockResolvedValue(apiOk(null));
  const { result } = renderHookWithProvider(() => ({ status: { ...useSetupStatus() }, finish: useCompleteSetup() }));
  await waitFor(() => expect(result.current.status.isSuccess).toBe(true));
  act(() => { void result.current.status.refetch(); });
  await waitFor(() => expect(result.current.status.isFetching).toBe(true));
  await act(async () => { await result.current.finish.mutateAsync(); });
  await act(async () => { resolve(incomplete); await stale; });
  await waitFor(() => expect(result.current.status.data?.setup_completed).toBe(true));
});
