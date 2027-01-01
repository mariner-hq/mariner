import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { LoginPage } from "@/pages/auth/LoginPage";
import { strings } from "@/lib/strings";

vi.mock("@/hooks/use-setup", () => ({
  useSetupDestination: () => async () => "/setup",
}));

// No network: the page's auth hooks are replaced so /auth/me and the first-run
// probe never fire.
vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: () => ({ data: undefined, error: undefined, isLoading: false }),
  useLogin: vi.fn(),
  useRegistrationOpen: vi.fn(),
}));

import { useLogin, useRegistrationOpen } from "@/hooks/use-auth";

const loginMock = vi.mocked(useLogin);
const registrationOpenMock = vi.mocked(useRegistrationOpen);
const loginMutateAsync = vi.fn();

function mockLogin() {
  loginMutateAsync.mockReset();
  loginMutateAsync.mockResolvedValue({ is_admin: false });
  loginMock.mockReturnValue({
    mutateAsync: loginMutateAsync,
    isPending: false,
    error: null,
  } as never);
}

function renderLoginPage(initialPath = "/login") {
  const rootRoute = createRootRoute({ component: Outlet });
  const loginRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/login",
    component: LoginPage,
  });
  const registerRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/register",
    component: () => <p>register screen</p>,
  });
  const homeRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => <p>home screen</p>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([loginRoute, registerRoute, homeRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  const queryClient = new QueryClient();
  return {
    router,
    ...render(
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    ),
  };
}

describe("LoginPage", () => {
  beforeEach(() => {
    registrationOpenMock.mockReturnValue({
      data: false,
      error: undefined,
      isLoading: false,
    } as never);
    mockLogin();
  });

  it("renders username, password, and submit controls", async () => {
    renderLoginPage();

    expect(await screen.findByLabelText("Username or Email")).toBeInTheDocument();
    expect(await screen.findByLabelText("Password")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Sign In" })).toBeInTheDocument();
  });

  it("keeps login usable while discovery is unavailable and offers retry", async () => {
    const refetch = vi.fn();
    registrationOpenMock.mockReturnValue({ isError: true, refetch } as never);
    renderLoginPage();
    expect(await screen.findByText(strings.setup.discoveryError)).toBeInTheDocument();
    expect(screen.getByLabelText(strings.auth.password)).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    expect(refetch).toHaveBeenCalledOnce();
  });

  it("does not offer SSO while the backend has no OIDC signal", async () => {
    renderLoginPage();

    expect(await screen.findByRole("button", { name: "Sign In" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Sign in with SSO" })).not.toBeInTheDocument();
  });

  it("redirects to registration on first run (no account exists yet)", async () => {
    registrationOpenMock.mockReturnValue({
      data: true,
      error: undefined,
      isLoading: false,
    } as never);

    renderLoginPage();

    expect(await screen.findByText("register screen")).toBeInTheDocument();
  });

  it("shows the session-expired banner when redirected after a 401", async () => {
    renderLoginPage("/login?reason=expired");

    expect(await screen.findByText(strings.auth.sessionExpired)).toBeInTheDocument();
  });

  it("sends the user back to the original target after signing in", async () => {
    loginMutateAsync.mockResolvedValue({ is_admin: true });
    const assignMock = vi.fn();
    const originalLocation = window.location;
    // jsdom's Location.assign is non-redefinable — swap the whole object.
    Object.defineProperty(window, "location", { configurable: true, value: { assign: assignMock } });
    try {
      renderLoginPage("/login?reason=expired&redirect=%2Flibrary%3Fq%3Dfilm");

      fireEvent.change(await screen.findByLabelText("Username or Email"), { target: { value: "alice" } });
      fireEvent.change(await screen.findByLabelText("Password"), { target: { value: "secret" } });
      fireEvent.click(await screen.findByRole("button", { name: "Sign In" }));

      await waitFor(() => expect(assignMock).toHaveBeenCalledWith("/library?q=film"));
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });

  it.each([
    { path: "/login", admin: false, destination: "/" },
    { path: "/login?redirect=%2Fconnect", admin: true, destination: "/connect" },
    { path: "/login", admin: true, destination: "/setup" },
    { path: "/login?redirect=%2F", admin: true, destination: "/setup" },
    { path: "/login?reason=expired&redirect=%2F", admin: true, destination: "/" },
  ])("routes $path to $destination (admin: $admin)", async ({ path, admin, destination }) => {
    loginMutateAsync.mockResolvedValue({ is_admin: admin });
    const assignMock = vi.fn();
    const originalLocation = window.location;
    Object.defineProperty(window, "location", { configurable: true, value: { assign: assignMock } });
    try {
      renderLoginPage(path);

      fireEvent.change(await screen.findByLabelText("Username or Email"), { target: { value: "alice" } });
      fireEvent.change(await screen.findByLabelText("Password"), { target: { value: "secret" } });
      fireEvent.click(await screen.findByRole("button", { name: "Sign In" }));

      await waitFor(() => expect(assignMock).toHaveBeenCalledWith(destination));
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });

  it("submits through the native form mechanism (Enter-to-submit, no key handlers)", async () => {
    const { container } = renderLoginPage();

    // The clean Enter-to-submit path: a real type="submit" button inside the
    // <form onSubmit> makes the browser fire implicit submission on Enter in
    // a text field — no keydown listeners involved.
    expect(await screen.findByRole("button", { name: "Sign In" })).toHaveAttribute("type", "submit");

    const form = container.querySelector<HTMLFormElement>("form");
    expect(form).not.toBeNull();
    if (form) fireEvent.submit(form);

    await waitFor(() => expect(loginMutateAsync).toHaveBeenCalledWith({ username: "", password: "" }));
  });

  it("surfaces failed credentials as a banner and marks the fields invalid", async () => {
    loginMock.mockReturnValue({
      mutateAsync: vi.fn(),
      isPending: false,
      error: { code: "unauthorized", message: "invalid username or password" },
    } as never);

    renderLoginPage();

    expect(await screen.findByRole("alert")).toHaveTextContent("invalid username or password");
    expect(screen.getByLabelText("Username or Email")).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByLabelText("Password")).toHaveAttribute("aria-invalid", "true");
  });
});
