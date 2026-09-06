import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";

import { PartyChatToast } from "@/features/player/components/party/PartyChatToast";
import { partyKeys } from "@/lib/query-keys";
import {
  PARTY_MESSAGE_TOAST_MAX,
  PARTY_MESSAGE_TOAST_MS,
} from "@/features/party/lib/party-constants";
import { strings } from "@/lib/strings";
import type { PartyChatMessage } from "@/features/party/lib/party-types";

function textMessage(id: number, body = "hello", from = "Bob"): PartyChatMessage {
  return { id, kind: "text", user_id: "u-2", display_name: from, body };
}

function renderToast(queryClient: QueryClient, open = false, onOpen = vi.fn()) {
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  const utils = render(createElement(PartyChatToast, { partyId: "p-1", open, onOpen }), { wrapper });
  return { ...utils, onOpen };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("PartyChatToast", () => {
  it("shows a pill for a text message that arrives while the drawer is closed, and auto-dismisses", async () => {
    const queryClient = new QueryClient();
    renderToast(queryClient);

    // A message arrives while the member watches with the chat closed.
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [textMessage(1, "بحبك ❤️")]);
      await vi.advanceTimersByTimeAsync(1);
    });
    const pill = screen.getByText(strings.party.chat.preview("Bob", "بحبك ❤️"));
    expect(pill).toBeInTheDocument();

    // Auto-dismiss after the preview window.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PARTY_MESSAGE_TOAST_MS);
    });
    expect(screen.queryByText(strings.party.chat.preview("Bob", "بحبك ❤️"))).not.toBeInTheDocument();
  });

  it("opens the chat when clicked (and never re-toasts the same message)", async () => {
    const queryClient = new QueryClient();
    const { onOpen } = renderToast(queryClient);
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [textMessage(1)]);
      await vi.advanceTimersByTimeAsync(1);
    });
    fireEvent.click(screen.getByRole("button", { name: strings.party.chat.preview("Bob", "hello") }));
    expect(onOpen).toHaveBeenCalled();
    expect(screen.queryByText(strings.party.chat.preview("Bob", "hello"))).not.toBeInTheDocument();

    // A later cache write with the same newest id must not resurrect the pill.
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [textMessage(1, "hello")]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(screen.queryByText(strings.party.chat.preview("Bob", "hello"))).not.toBeInTheDocument();
  });

  it("stays quiet while the drawer is open (the feed is on screen) and for reactions", async () => {
    const queryClient = new QueryClient();
    renderToast(queryClient, true);
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [
        textMessage(1),
        { id: 2, kind: "reaction", user_id: "u-2", display_name: "Bob", body: "🔥" },
      ]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(screen.queryByRole("button", { name: strings.party.chat.preview("Bob", "hello") })).not.toBeInTheDocument();
    // Reactions never toast (they fly over the picture instead).
    expect(screen.queryByText("🔥")).not.toBeInTheDocument();
  });

  it("does not toast pre-existing history on mount", () => {
    const queryClient = new QueryClient();
    queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [textMessage(5, "old")]);
    renderToast(queryClient);
    expect(screen.queryByText(strings.party.chat.preview("Bob", "old"))).not.toBeInTheDocument();
  });

  it("stacks consecutive arrivals and dismisses each pill on its own timer", async () => {
    const queryClient = new QueryClient();
    renderToast(queryClient);
    const first = strings.party.chat.preview("Ann", "first");
    const second = strings.party.chat.preview("Bob", "second");

    // Message one lands at t=0.
    await act(async () => {
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [textMessage(1, "first", "Ann")]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(screen.getByText(first)).toBeInTheDocument();

    // Message two lands at t=2s — BOTH are up (newest never replaces).
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
      queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), [
        textMessage(1, "first", "Ann"),
        textMessage(2, "second", "Bob"),
      ]);
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(screen.getByText(first)).toBeInTheDocument();
    expect(screen.getByText(second)).toBeInTheDocument();

    // The first pill's 5 s timer expires at t=5s — the second is untouched.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3_000);
    });
    expect(screen.queryByText(first)).not.toBeInTheDocument();
    expect(screen.getByText(second)).toBeInTheDocument();

    // The second pill expires on ITS own timer at t=7s.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
    });
    expect(screen.queryByText(second)).not.toBeInTheDocument();
  });

  it("caps the stack at the newest pills (the drawer holds the full feed)", async () => {
    const queryClient = new QueryClient();
    renderToast(queryClient);

    // A burst of six messages arrives back-to-back.
    for (let i = 1; i <= 6; i++) {
      await act(async () => {
        const history = Array.from({ length: i }, (_, idx) => textMessage(idx + 1, `m${idx + 1}`));
        queryClient.setQueryData<PartyChatMessage[]>(partyKeys.chat("p-1"), history);
        await vi.advanceTimersByTimeAsync(1);
      });
    }
    const buttons = screen.getAllByRole("button");
    expect(buttons).toHaveLength(PARTY_MESSAGE_TOAST_MAX);
    // The oldest arrivals dropped; the newest is up.
    expect(screen.queryByText(strings.party.chat.preview("Bob", "m1"))).not.toBeInTheDocument();
    expect(screen.queryByText(strings.party.chat.preview("Bob", "m2"))).not.toBeInTheDocument();
    expect(screen.getByText(strings.party.chat.preview("Bob", "m6"))).toBeInTheDocument();
  });
});
