import { createMemoryHistory, createRouter, RouterProvider } from "@tanstack/react-router";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { strings } from "@/lib/strings";
import { authKeys } from "@/lib/query-keys";
import { authGuardRoute, rootRoute } from "@/routes/layout.routes";
import { connectRoute, loginRoute } from "@/routes/auth.routes";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { authSession } from "@/test/mocks/auth";

const clientRef = vi.hoisted<{ current: ReturnType<typeof createClientMockShape> | null }>(() => ({ current: null }));
vi.mock("@/lib/client", () => {
  clientRef.current = createClientMockShape();
  return { client: clientRef.current };
});
vi.mock("@/components/shell/AppShell", () => ({ AppShell: () => null }));
vi.mock("@/pages/auth/LoginPage", () => ({ LoginPage: () => <div>Login</div> }));
vi.mock("@/features/player/PlayerProvider", () => ({
  PlayerProvider: ({ children }: { children: React.ReactNode }) => children,
}));

const mocks = createClientMocksFromRef(clientRef);
const me = mocks("auth.me.get");
const approve = mocks("auth.device.approve.post");
const text = strings.connect;
const routeTree = rootRoute.addChildren([authGuardRoute.addChildren([connectRoute]), loginRoute]);

function open() {
  const history = createMemoryHistory({ initialEntries: ["/connect"] });
  const router = createRouter({ routeTree, history });
  return { router, ...renderWithProvider(<RouterProvider router={router} />) };
}

beforeEach(() => {
  me.mockReset().mockResolvedValue(apiOk(authSession({ username: "alice" }).data));
  approve.mockReset().mockResolvedValue(apiOk(undefined));
});

async function review() {
  const input = await screen.findByLabelText(text.code);
  expect(screen.getByText("@alice")).toBeInTheDocument();
  expect(screen.getByText(text.review)).toBeDisabled();
  fireEvent.change(input, { target: { value: "abcd2345" } });
  fireEvent.click(screen.getByText(text.review));
  expect(screen.getByText("ABCD-2345")).toBeInTheDocument();
  expect(approve).not.toHaveBeenCalled();
}

it("sends a signed-out visitor to login with only the connect path", async () => {
  me.mockResolvedValue({ response: new Response(null, { status: 401 }) });
  const { router } = open();
  await screen.findByText("Login");
  expect(router.state.location.search).toEqual({ redirect: "/connect" });
  expect(approve).not.toHaveBeenCalled();
});

it.each([true, false])("requires an explicit decision (approve=%s) and clears the displayed code", async (allow) => {
  const { router } = open();
  await review();
  fireEvent.click(screen.getByText(allow ? text.approve : text.reject));
  await screen.findByText(allow ? text.approved : text.rejected);
  expect(approve).toHaveBeenCalledExactlyOnceWith({
    expected_user_id: "u1", user_code: "ABCD-2345", approve: allow,
  });
  expect(screen.queryByText("ABCD-2345")).toBeNull();
  expect(router.state.location.href).toBe("/connect");
});

it("discards the review when another account takes over the browser", async () => {
  const { queryClient } = open();
  await review();
  me.mockResolvedValue(apiOk(authSession({ id: "u2", username: "bob" }).data));
  await act(() => queryClient.invalidateQueries({ queryKey: authKeys.me }));
  await screen.findByText("@bob");
  expect(screen.getByLabelText(text.code)).toHaveValue("");
  expect(approve).not.toHaveBeenCalled();
});

it("prevents a stale confirmation from being resubmitted after a server conflict", async () => {
  approve.mockResolvedValue({ error: { code: "conflict", message: "changed" } });
  open();
  await review();
  fireEvent.click(screen.getByText(text.approve));
  await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(text.changed));
  expect(screen.queryByText(text.approve)).toBeNull();
});

it.each([
  ["bad_request", text.invalid],
  ["too_many_requests", strings.apiErrors.too_many_requests],
])("handles %s without automatically resending the code", async (code, message) => {
  approve.mockResolvedValue({ error: { code, message: "private diagnostic" } });
  open();
  await review();
  fireEvent.click(screen.getByText(text.approve));
  expect(await screen.findByRole("alert")).toHaveTextContent(message);
  fireEvent.click(screen.getByText(strings.common.back));
  expect(screen.getByLabelText(text.code)).toBeInTheDocument();
  expect(approve).toHaveBeenCalledOnce();
});
