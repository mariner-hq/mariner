import { createMemoryHistory, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { authGuardRoute, rootRoute, shellRoute } from "@/routes/layout.routes";
import { partyRoute, remoteRoute } from "@/routes/party.routes";

vi.mock("@/pages/auth/AuthGuard", async () => ({ AuthGuard: (await import("@tanstack/react-router")).Outlet }));
vi.mock("@/components/shell/AppShell", async () => ({ AppShell: (await import("@tanstack/react-router")).Outlet }));
vi.mock("@/features/party/PartyLobbyPage", () => ({ PartyLobbyPage: () => <div>Lobby</div> }));
const remote = vi.hoisted(() => vi.fn(() => <div>Remote</div>));
vi.mock("@/pages/party/RemotePage", () => ({ RemotePage: remote }));

const home = createRoute({ getParentRoute: () => shellRoute, path: "/", component: () => <div>Home</div> });
const routeTree = rootRoute.addChildren([
  authGuardRoute.addChildren([shellRoute.addChildren([home, partyRoute]), remoteRoute]),
]);

it.each([["/remote", "Home"], ["/party/p-1", "Lobby"]])("handles direct entry to %s", async (path, title) => {
  const history = createMemoryHistory({ initialEntries: [path] });
  const router = createRouter({ routeTree, history });
  render(<RouterProvider router={router} />);
  expect(await screen.findByText(title)).toBeInTheDocument();
  expect(history.location.pathname).toBe(path === "/remote" ? "/" : path);
  expect(history.length).toBe(1);
  expect(remote).not.toHaveBeenCalled();
});
