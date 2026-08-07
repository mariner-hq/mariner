import { useQuery } from "@tanstack/react-query";
import { mockDevices, mockHealthReport, mockRequests, mockShareTokens, mockWebhooks } from "@/lib/mock";
import { adminSettingKeys } from "@/lib/query-keys";

export type { HealthIssue, MockDevice, MockRequest, MockShareToken, MockWebhook } from "@/lib/mock";

export function useWebhooks() {
  return useQuery({
    queryKey: adminSettingKeys.webhooks,
    queryFn: async () => mockWebhooks,
    initialData: mockWebhooks,
  });
}

export function useDevices() {
  return useQuery({
    queryKey: adminSettingKeys.devices,
    queryFn: async () => mockDevices,
    initialData: mockDevices,
  });
}

export function useHealthReport() {
  return useQuery({
    queryKey: adminSettingKeys.health,
    queryFn: async () => mockHealthReport,
    initialData: mockHealthReport,
  });
}

export function useRequests() {
  return useQuery({
    queryKey: adminSettingKeys.requests,
    queryFn: async () => mockRequests,
    initialData: mockRequests,
  });
}

export function useShareTokens() {
  return useQuery({
    queryKey: adminSettingKeys.shareTokens,
    queryFn: async () => mockShareTokens,
    initialData: mockShareTokens,
  });
}
