import { useQuery } from "@tanstack/react-query";
import { getUserSettings, mockUsers } from "@/lib/mock";
import { adminUserKeys } from "@/lib/query-keys";

export type { UserSettings } from "@/lib/mock";

export function useAdminUsers() {
  return useQuery({
    queryKey: adminUserKeys.all,
    queryFn: async () => mockUsers,
    initialData: mockUsers,
  });
}

export function useAdminUser(id: string) {
  return useQuery({
    queryKey: adminUserKeys.detail(id),
    queryFn: async () => mockUsers.find((user) => user.id === id),
    initialData: mockUsers.find((user) => user.id === id),
  });
}

/** Per-user settings (parental controls, screen time, watch stats). */
export function useUserSettings(id: string) {
  return useQuery({
    queryKey: adminUserKeys.settings(id),
    queryFn: async () => getUserSettings(id),
    initialData: getUserSettings(id),
  });
}
