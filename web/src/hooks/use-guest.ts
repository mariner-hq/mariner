import { useQuery } from "@tanstack/react-query";
import { mockGuestRequestItem, mockItems } from "@/lib/mock";
import { guestKeys } from "@/lib/query-keys";

/** Guest library grid (token-scoped browse, MAR-036). */
export function useGuestLibraryItems() {
  return useQuery({
    queryKey: guestKeys.items,
    queryFn: async () => mockItems.slice(0, 8),
    initialData: mockItems.slice(0, 8),
  });
}

/** Preview card on the guest request page. */
export function useGuestRequestItem() {
  return useQuery({
    queryKey: guestKeys.requestItem,
    queryFn: async () => mockGuestRequestItem,
    initialData: mockGuestRequestItem,
  });
}
