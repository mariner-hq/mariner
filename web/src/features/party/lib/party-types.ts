import type { components } from "@/types/api";

/**
 * Typed views of the party room-channel SSE payloads (server → clients): each
 * message is `event: <name>` + `data: <json>`, and the payload shapes mirror
 * the generated API DTOs.
 */

export type PartySeat = components["schemas"]["PartySeatDto"];
export type PartyMember = components["schemas"]["PartyMemberDto"];
export type PartyTransport = components["schemas"]["PartyTransportDto"];
export type PartySessionInfo = components["schemas"]["PartySessionDto"];
export type PartyDetail = components["schemas"]["PartyDetailResponse"];
export type PartySummary = components["schemas"]["PartySummaryResponse"];

/** One room-chat entry; `kind` is narrowed from the generated DTO's string. */
export interface PartyChatMessage {
  /** The room's monotonic counter — the single order source. */
  id: number;
  kind: "text" | "reaction";
  user_id: string;
  display_name: string;
  /** The sender's profile avatar key at send time. */
  avatar_key?: string | null;
  /** The text body, or the reaction emoji. */
  body: string;
}

/** Party `state` values as the server serializes them (snake_case). */
export type PartyState = "lobby" | "live";

/** Why a party ended. `item_completed` is only a client-side label for the
 *  gone-room fallback: the server ends the room by presence, so its terminal
 *  event is `stream_failed`. */
export type PartyEndReason = "item_completed" | "stream_failed";

/** The five room-channel event names. The generated union is authoritative. */
export const PARTY_EVENT_NAMES = [
  "party.updated",
  "party.transport",
  "party.live",
  "party.chat",
  "party.ended",
] as const satisfies readonly components["schemas"]["PartyEventName"][];
export type PartyEventName = components["schemas"]["PartyEventName"];

/** Viewer-stream presence hints (discovery/teardown), not room events. */
export const PARTY_PRESENCE_EVENT_NAMES = [
  "party.created",
  "party.ended",
] as const satisfies readonly components["schemas"]["PresenceEventName"][];
export type PartyPresenceEventName = components["schemas"]["PresenceEventName"];

/** Seats/state/transport change (join, leave, ready, away, live). */
export interface PartyUpdatedEvent {
  event: "party.updated";
  state: PartyState;
  seats: PartySeat[];
  transport: PartyTransport | null;
}

/** Timeline/session change (play, pause, seek, re-mint, heartbeat). */
export interface PartyTransportEvent {
  event: "party.transport";
  transport: PartyTransport;
}

/** Start happened — every lobby member navigates to the player. */
export interface PartyLiveEvent {
  event: "party.live";
  transport: PartyTransport;
}

export interface PartyChatEvent {
  event: "party.chat";
  message: PartyChatMessage;
}

export interface PartyEndedEvent {
  event: "party.ended";
  reason: PartyEndReason;
}

export type PartyRoomEvent =
  | PartyUpdatedEvent
  | PartyTransportEvent
  | PartyLiveEvent
  | PartyChatEvent
  | PartyEndedEvent;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null;

const isPartyState = (value: unknown): value is PartyState =>
  value === "lobby" || value === "live";

const isPartyEndReason = (value: unknown): value is PartyEndReason =>
  value === "item_completed" || value === "stream_failed";

/** Parse and shallowly validate one room payload; malformed payloads return
 *  null so the stream layer can drop them. */
export function parsePartyRoomEvent(payload: unknown): PartyRoomEvent | null {
  if (!isRecord(payload)) return null;
  switch (payload.event) {
    case "party.updated": {
      if (!isPartyState(payload.state) || !Array.isArray(payload.seats)) return null;
      const transport = isRecord(payload.transport) ? (payload.transport as PartyTransport) : null;
      return {
        event: "party.updated",
        state: payload.state,
        seats: payload.seats as PartySeat[],
        transport,
      };
    }
    case "party.transport":
    case "party.live": {
      if (!isRecord(payload.transport)) return null;
      return {
        event: payload.event,
        transport: payload.transport as PartyTransport,
      };
    }
    case "party.ended": {
      if (!isPartyEndReason(payload.reason)) return null;
      return { event: "party.ended", reason: payload.reason };
    }
    case "party.chat": {
      const message = payload.message;
      if (!isRecord(message)) return null;
      if (typeof message.id !== "number" || typeof message.body !== "string") return null;
      if (message.kind !== "text" && message.kind !== "reaction") return null;
      if (typeof message.user_id !== "string" || typeof message.display_name !== "string") {
        return null;
      }
      return {
        event: "party.chat",
        message: {
          id: message.id,
          kind: message.kind,
          user_id: message.user_id,
          display_name: message.display_name,
          avatar_key: typeof message.avatar_key === "string" ? message.avatar_key : null,
          body: message.body,
        },
      };
    }
    default:
      return null;
  }
}

export function partyEventsUrl(partyId: string): string {
  return `/api/v1/parties/${partyId}/events`;
}
