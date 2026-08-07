import { useQuery } from "@tanstack/react-query";
import { mockGuestRequestItem, mockItems } from "@/lib/mock";
import { guestKeys } from "@/lib/query-keys";

/** The guest grid slice — one computation, not a per-render slice. */
const GUEST_ITEMS = mockItems.slice(0, 8);

/** Guest library grid (token-scoped browse, MAR-036). */
export function useGuestLibraryItems() {
  return useQuery({
    queryKey: guestKeys.items,
    queryFn: async () => GUEST_ITEMS,
    initialData: GUEST_ITEMS,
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
