import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import {
  WEBHOOK_EVENT_CATALOG,
  useCreateWebhook,
  useDeleteWebhook,
  useWebhookTest,
  useWebhooks,
} from "@/hooks/use-webhooks";
import { webhookKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type WebhookConfigResponse = components["schemas"]["WebhookConfigResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGetMock = mocks("webhooks.list.get");
const listPostMock = mocks("webhooks.list.post");
const deleteMock = mocks("webhooks.deleteById.delete");
const testPostMock = mocks("webhooks.test.post");

const WEBHOOK: WebhookConfigResponse = {
  id: "wh-1",
  url: "https://example.com/hook",
  event_types: ["library.scanned", "stream.started"],
  enabled: true,
  created_by: "admin",
  created_at: 1_700_000_000,
};

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  deleteMock.mockReset();
  testPostMock.mockReset();
});

/** renderHook with a spy-able QueryClient so mutation tests can assert the
 *  exact invalidation call (webhookKeys.all). Wrapper is built with
 *  createElement because this file is `.ts` — no JSX syntax allowed. */
function renderMutationHook<Result>(hook: () => Result) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  const rendered = renderHook(hook, { wrapper });
  return { ...rendered, invalidateSpy };
}

describe("use-webhooks hooks", () => {
  it("useWebhooks loads the webhook configs from the API", async () => {
    listGetMock.mockResolvedValue(apiOk({ items: [WEBHOOK] }));

    const { result } = renderHookWithProvider(() => useWebhooks());
    expect(result.current.isPending).toBe(true);

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([WEBHOOK]);
  });

  it("useWebhooks surfaces API errors", async () => {
    listGetMock.mockRejectedValue(new Error("boom"));

    const { result } = renderHookWithProvider(() => useWebhooks());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
  });

  it("useCreateWebhook posts url + event_types and invalidates the list", async () => {
    listPostMock.mockResolvedValue(apiOk(WEBHOOK));
    const { result, invalidateSpy } = renderMutationHook(() => useCreateWebhook());

    await result.current.mutateAsync({ url: "https://example.com/hook", event_types: ["stream.started"] });

    expect(listPostMock).toHaveBeenCalledWith({ url: "https://example.com/hook", event_types: ["stream.started"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: webhookKeys.all });
  });

  it("useDeleteWebhook deletes by id and invalidates the list", async () => {
    deleteMock.mockResolvedValue(apiOk(undefined));
    const { result, invalidateSpy } = renderMutationHook(() => useDeleteWebhook());

    await result.current.mutateAsync("wh-1");

    expect(deleteMock).toHaveBeenCalledWith("wh-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: webhookKeys.all });
  });

  it("useDeleteWebhook surfaces a failed delete as an error", async () => {
    deleteMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "webhook not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => useDeleteWebhook());
    await expect(result.current.mutateAsync("wh-1")).rejects.toMatchObject({ code: "not_found" });

    expect(deleteMock).toHaveBeenCalledWith("wh-1");
  });

  it("useWebhookTest posts the id and resolves the delivery result", async () => {
    testPostMock.mockResolvedValue(apiOk({ delivered: true }));

    const { result } = renderHookWithProvider(() => useWebhookTest());
    const outcome = await result.current.mutateAsync("wh-1");

    expect(testPostMock).toHaveBeenCalledWith("wh-1");
    expect(outcome).toEqual({ delivered: true });
  });

  it("exposes the backend event catalog without invented names", () => {
    expect(WEBHOOK_EVENT_CATALOG).toContain("library.scanned");
    expect(WEBHOOK_EVENT_CATALOG).toContain("item.metadata_updated");
    expect(WEBHOOK_EVENT_CATALOG).toContain("scan_schedule.updated");
    expect(WEBHOOK_EVENT_CATALOG).toContain("trickplay.batch_progress");
  });
});
