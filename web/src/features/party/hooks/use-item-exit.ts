import { useCallback } from "react";
import { useNavigate } from "@tanstack/react-router";

/** Navigate to the played item, falling back to home when the id is unknown;
 *  `/party/{id}` may already be gone when the last leaver tears the room down. */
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
