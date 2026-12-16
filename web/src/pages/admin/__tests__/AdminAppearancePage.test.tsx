import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { AdminAppearancePage } from "@/pages/admin/AdminAppearancePage";
import { ThemeProvider } from "@/features/theming/ThemeProvider";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ThemeSummaryResponse = components["schemas"]["ThemeSummaryResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGetMock = mocks("theme.themes.get");
const importMock = mocks("theme.admin.themes.import.post");
const engineGetMock = mocks("theme.admin.themes.engine.get");
const enginePutMock = mocks("theme.admin.themes.engine.put");

const BUILTIN: ThemeSummaryResponse = {
  id: "mariner-dark",
  name: "Server-provided dark theme name",
  description: "The default dark-first appearance.",
  source: "builtin",
  active: true,
};

const UPLOAD: ThemeSummaryResponse = {
  id: "custom",
  name: "Custom",
  description: "A custom package.",
  source: "upload",
  active: false,
};

function renderPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: "auth-guard",
    component: Outlet,
  });
  const shellRoute = createRoute({
    getParentRoute: () => authGuardRoute,
    id: "shell",
    component: Outlet,
  });
  const appearanceRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/appearance",
    component: AdminAppearancePage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([shellRoute.addChildren([appearanceRoute])]),
    ]),
    history: createMemoryHistory({ initialEntries: ["/admin/appearance"] }),
  });
  return renderWithProvider(
    <ThemeProvider>
      <RouterProvider router={router} />
    </ThemeProvider>,
  );
}

beforeEach(() => {
  listGetMock.mockReset();
  importMock.mockReset();
  engineGetMock.mockReset();
  enginePutMock.mockReset();
  engineGetMock.mockResolvedValue(apiOk({ enabled: true }));
});

afterEach(() => {
  cleanup();
  const root = document.documentElement;
  for (const attribute of [
    "data-theme",
    "data-color-scheme",
    "data-nav",
    "data-nav-set",
    "data-targets",
    "data-density",
    "data-content",
    "data-hero",
    "data-cards",
    "data-motion",
    "data-chrome",
    "data-focus",
    "data-type-scale",
  ]) {
    root.removeAttribute(attribute);
  }
  const stale: string[] = [];
  for (let index = 0; index < root.style.length; index += 1) {
    const property = root.style.item(index);
    if (property.startsWith("--theme-")) stale.push(property);
  }
  for (const property of stale) root.style.removeProperty(property);
});

describe("AdminAppearancePage", () => {
  it("renders the catalog with source and active badges", async () => {
    listGetMock.mockResolvedValue(apiOk([BUILTIN, UPLOAD]));
    renderPage();

    expect(
      await screen.findByRole("heading", { name: strings.admin.appearance.title }),
    ).toBeInTheDocument();
    expect(
      (await screen.findAllByText(strings.builtinThemes["mariner-dark"].name)).length,
    ).toBeGreaterThan(1);
    expect(screen.getByText(strings.builtinThemes["mariner-dark"].description)).toBeInTheDocument();
    expect(screen.getByText("Custom")).toBeInTheDocument();
    expect(screen.getByText("A custom package.")).toBeInTheDocument();
    expect(screen.getByText(strings.admin.appearance.builtin)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.appearance.upload)).toBeInTheDocument();
    expect(screen.getByText(strings.admin.appearance.active)).toBeInTheDocument();
  });

  it("previews a valid package and imports it", async () => {
    listGetMock.mockResolvedValue(apiOk([BUILTIN]));
    importMock.mockResolvedValue(apiOk({ ...UPLOAD, active: false }));
    renderPage();

    const input = await screen.findByLabelText(strings.admin.appearance.import);
    const file = new File(
      [
        JSON.stringify({
          schema: 1,
          id: "custom",
          name: "Custom",
          tokens: { surface: "#000" },
        }),
      ],
      "custom.json",
      { type: "application/json" },
    );
    fireEvent.change(input, { target: { files: [file] } });

    expect(await screen.findByText(/Previewing: Custom/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.admin.appearance.import }));

    await waitFor(() =>
      expect(importMock).toHaveBeenCalledWith({
        manifest: expect.objectContaining({ id: "custom" }),
      }),
    );
  });

  it("shows a validation error for an invalid file", async () => {
    listGetMock.mockResolvedValue(apiOk([BUILTIN]));
    renderPage();

    const input = await screen.findByLabelText(strings.admin.appearance.import);
    const file = new File(["not json"], "bad.json", { type: "application/json" });
    fireEvent.change(input, { target: { files: [file] } });

    expect(await screen.findByRole("alert")).toHaveTextContent(/not valid JSON/);
  });

  it("toggles the engine kill switch and reloads the document", async () => {
    listGetMock.mockResolvedValue(apiOk([BUILTIN]));
    enginePutMock.mockResolvedValue(apiOk({ enabled: false }));
    const originalLocation = window.location;
    const reloadMock = vi.fn();
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { reload: reloadMock },
    });
    try {
      renderPage();

      const toggle = await screen.findByRole("switch", {
        name: strings.admin.appearance.engineTitle,
      });
      await waitFor(() => expect(toggle).toBeEnabled());
      expect(toggle).toBeChecked();
      fireEvent.click(toggle);

      await waitFor(() => expect(enginePutMock).toHaveBeenCalledWith({ enabled: false }));
      await waitFor(() => expect(reloadMock).toHaveBeenCalled());
    } finally {
      Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
    }
  });
});
