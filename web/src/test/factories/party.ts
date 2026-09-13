import type { components } from "@/types/api";

export type PartyDetail = components["schemas"]["PartyDetailResponse"];
export type PartySeat = PartyDetail["seats"][number];

/** One party seat; connected by default (the lobby tests' common case). */
export function makePartySeat(
  userId: string,
  name: string,
  ready: boolean,
  connected = true,
): PartySeat {
  return { user_id: userId, display_name: name, ready, connected };
}

/** A lobby-state party with two seats (Alice, Bob), neither ready. */
export function makePartyDetail(overrides: Partial<PartyDetail> = {}): PartyDetail {
  return {
    id: "p-1",
    item_id: "item-1",
    item_title: "The Silent Void",
    poster_url: "/api/v1/items/item-1/images/poster",
    state: "lobby",
    created_by: { user_id: "u-2", display_name: "Bob" },
    seats: [makePartySeat("u-1", "Alice", false), makePartySeat("u-2", "Bob", false)],
    transport: null,
    duration_seconds: 2_590,
    recent_chat: [],
    ...overrides,
  };
}
