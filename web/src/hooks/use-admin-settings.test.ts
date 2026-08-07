import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useDevices, useHealthReport, useRequests, useShareTokens, useWebhooks } from "@/hooks/use-admin-settings";

describe("use-admin-settings hooks", () => {
  it("useWebhooks returns the webhook list", () => {
    const { result } = renderHookWithProvider(() => useWebhooks());
    const webhooks = result.current.data ?? [];
    expect(webhooks.length).toBeGreaterThan(0);
    expect(webhooks.every((webhook) => webhook.url.length > 0)).toBe(true);
  });

  it("useDevices returns paired devices", () => {
    const { result } = renderHookWithProvider(() => useDevices());
    const devices = result.current.data ?? [];
    expect(devices.length).toBeGreaterThan(0);
    expect(devices.some((device) => device.current)).toBe(true);
  });

  it("useHealthReport returns health issues", () => {
    const { result } = renderHookWithProvider(() => useHealthReport());
    expect((result.current.data ?? []).length).toBeGreaterThan(0);
  });

  it("useRequests returns the request inbox", () => {
    const { result } = renderHookWithProvider(() => useRequests());
    expect((result.current.data ?? []).length).toBeGreaterThan(0);
  });

  it("useShareTokens returns active tokens", () => {
    const { result } = renderHookWithProvider(() => useShareTokens());
    const tokens = result.current.data ?? [];
    expect(tokens.length).toBeGreaterThan(0);
    expect(tokens.some((token) => token.status === "active")).toBe(true);
  });
});
