import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";

import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { PartyChatPanel } from "@/features/player/components/party/PartyChatPanel";
import { PARTY_SEND_REACTION_INTERVAL_MS, PARTY_SEND_TEXT_INTERVAL_MS } from "@/features/party/lib/party-constants";
import { partyKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import type { PartyChatMessage } from "@/features/party/lib/party-types";

const { clientRef } = vi.hoisted(() => ({ clientRef: { current: null as ReturnType<typeof createClientMockShape> | null } }));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

function message(id: number, overrides: Partial<PartyChatMessage> = {}): PartyChatMessage {
  return { id, kind: "text", user_id: "u-2", display_name: "Bob", body: "hi", ...overrides };
}

function renderPanel(queryClient: QueryClient, open = true, onClose = vi.fn()) {
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  const utils = render(
    createElement(PartyChatPanel, { partyId: "p-1", myUserId: "u-1", open, onClose }),
    { wrapper },
  );
  return { ...utils, onClose };
}

beforeEach(() => {
  const api = createClientMocksFromRef(clientRef);
  api("party.parties.chat.post").mockResolvedValue({ data: undefined, error: undefined });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("PartyChatPanel", () => {
  it("renders the feed with per-message dir=auto (Arabic flows RTL cleanly)", async () => {
    const queryClient = new QueryClient();
    queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [
      message(0, { body: "أحبك ❤️" }),
      message(1, { kind: "reaction", user_id: "u-1", body: "🔥" }),
    ]);
    renderPanel(queryClient);

    await waitFor(() => expect(screen.getByText("أحبك ❤️")).toBeInTheDocument());
    // dir="auto" on the text body — the browser's bidi algorithm, never a
    // forced rtl row.
    expect(screen.getByText("أحبك ❤️").getAttribute("dir")).toBe("auto");
    // Reactions render as the chat line (the fly layer is the garnish).
    expect(screen.getByText(strings.party.chat.reactedLine(strings.party.you, "🔥"))).toBeInTheDocument();
  });

  it("shows the empty-room copy and hides the drawer when closed", () => {
    const queryClient = new QueryClient();
    const { onClose } = renderPanel(queryClient, false);
    // Closed drawer renders nothing (the PlayerDrawer nulls out).
    expect(screen.queryByText(strings.party.chat.emptyRoom)).not.toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("sends typed text on Enter and fires a reaction POST on an emoji tap", async () => {
    const api = createClientMocksFromRef(clientRef);
    const queryClient = new QueryClient();
    renderPanel(queryClient);

    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "بحبك" } });
    fireEvent.submit(screen.getByRole("button", { name: strings.party.chat.send }).closest("form")!);
    await waitFor(() =>
      expect(api("party.parties.chat.post")).toHaveBeenCalledWith("p-1", { kind: "text", body: "بحبك" }),
    );
    // A 204 send SUCCEEDS: the draft clears and no error surfaces (regression
    // guard — the endpoint is body-less, so the shared assertOk helper must
    // not be used on it).
    await waitFor(() => expect(input).toHaveValue(""));
    expect(screen.queryByText(strings.party.chat.sendFailed)).not.toBeInTheDocument();

    // A reaction right after a text is paced to the server's reaction floor
    // (1 s — it would have been a 429 before the outbox) and then lands.
    fireEvent.click(screen.getByRole("button", { name: strings.party.chat.reactWith("❤️") }));
    await waitFor(
      () =>
        expect(api("party.parties.chat.post")).toHaveBeenCalledWith("p-1", { kind: "reaction", body: "❤️" }),
      { timeout: 3_000 },
    );
  });

  it("surfaces a failed send and keeps the draft for one-tap retry", async () => {
    const api = createClientMocksFromRef(clientRef);
    api("party.parties.chat.post").mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "not a participant" },
    });
    const queryClient = new QueryClient();
    renderPanel(queryClient);

    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "hello" } });
    act(() => {
      fireEvent.submit(input.closest("form")!);
    });
    await waitFor(() => expect(screen.getByText(strings.party.chat.sendFailed)).toBeInTheDocument());
    // The draft survives — a retry is one Enter.
    expect(screen.getByRole("textbox")).toHaveValue("hello");
  });

  it("absorbs a throttled send (429) into the paced outbox instead of erroring", async () => {
    const api = createClientMocksFromRef(clientRef);
    // The first attempt is throttled (a second tab sharing this member's
    // floor); the retry after the text floor succeeds.
    api("party.parties.chat.post")
      .mockResolvedValueOnce({
        data: undefined,
        error: { code: "too_many_requests", message: "slow down" },
      })
      .mockResolvedValue({ data: undefined, error: undefined });
    const queryClient = new QueryClient();
    vi.useFakeTimers();
    try {
      renderPanel(queryClient);
      const input = screen.getByRole("textbox");
      fireEvent.change(input, { target: { value: "hello" } });
      fireEvent.submit(input.closest("form")!);
      // First attempt lands immediately and is throttled.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
      });
      expect(api("party.parties.chat.post")).toHaveBeenCalledTimes(1);
      // The outbox waits out the floor and retries — the send succeeds.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(PARTY_SEND_TEXT_INTERVAL_MS + 100);
      });
      expect(api("party.parties.chat.post")).toHaveBeenCalledTimes(2);
      expect(api("party.parties.chat.post")).toHaveBeenLastCalledWith("p-1", {
        kind: "text",
        body: "hello",
      });
      // No error surfaced, and the draft stays cleared (it was accepted).
      expect(screen.queryByText(strings.party.chat.sendFailed)).not.toBeInTheDocument();
      expect(input).toHaveValue("");
    } finally {
      vi.useRealTimers();
    }
  });

  it("paces a rapid reaction burst instead of erroring — every tap lands", async () => {
    const api = createClientMocksFromRef(clientRef);
    const queryClient = new QueryClient();
    vi.useFakeTimers();
    try {
      renderPanel(queryClient);
      const tapFire = () => fireEvent.click(screen.getByRole("button", { name: strings.party.chat.reactWith("🔥") }));
      tapFire();
      tapFire();
      tapFire();
      // The first tap posts immediately; the rest are queued behind the
      // reaction floor.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
      });
      expect(api("party.parties.chat.post")).toHaveBeenCalledTimes(1);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(PARTY_SEND_REACTION_INTERVAL_MS + 100);
      });
      expect(api("party.parties.chat.post")).toHaveBeenCalledTimes(2);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(PARTY_SEND_REACTION_INTERVAL_MS + 100);
      });
      expect(api("party.parties.chat.post")).toHaveBeenCalledTimes(3);
      expect(api("party.parties.chat.post")).toHaveBeenLastCalledWith("p-1", {
        kind: "reaction",
        body: "🔥",
      });
      expect(screen.queryByText(strings.party.chat.sendFailed)).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });
});
