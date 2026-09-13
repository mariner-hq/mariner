import { useCallback } from "react";
import { useNavigate } from "@tanstack/react-router";

/** Navigate to a played item's page, falling back to home when the id is
 *  unknown. The party-exit destination for both surfaces: `/party/{id}` may be
 *  gone because the last leaver tears the room down. */
export function useItemExit() {
  const navigate = useNavigate();
  return useCallback(
    (itemId: string | null | undefined) => {
      if (itemId) void navigate({ to: "/item/$id", params: { id: itemId } });
      else void navigate({ to: "/" });
    },
    [navigate],
  );
}
