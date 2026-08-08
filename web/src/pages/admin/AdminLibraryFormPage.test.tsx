import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { AdminLibraryFormPage } from "@/pages/admin/AdminLibraryFormPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      getById: { get: vi.fn() },
      list: { post: vi.fn() },
      update: { put: vi.fn() },
      detect_folders: { get: vi.fn() },
    },
  },
}));

import { client } from "@/lib/client";

const getByIdMock = vi.mocked(client.libraries.getById.get);
const createMock = vi.mocked(client.libraries.list.post);
const updateMock = vi.mocked(client.libraries.update.put);
const detectMock = vi.mocked(client.libraries.detect_folders.get);

const LIBRARY = {
  id: "lib-1",
  name: "Movies",
  type: "movie",
  path: "/media/movies",
  last_scan_at: 1_700_000_000,
  scan_status: "idle",
  item_count: 3,
  created_at: 0,
  updated_at: 0,
};

// Mirrors the app's route nesting (router.ts) so the page's
// `useSearch({ from: "/auth-guard/shell/admin/libraries/new" })` resolves.
function renderAdminLibraryForm(initialEntry: string) {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const libraryFormRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/libraries/new",
    validateSearch: (search: Record<string, unknown>) => ({
      library: typeof search.library === "string" ? search.library : undefined,
    }),
    component: AdminLibraryFormPage,
  });
  const librariesRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/libraries",
    component: () => null,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([shellRoute.addChildren([libraryFormRoute, librariesRoute])]),
    ]),
    history: createMemoryHistory({ initialEntries: [initialEntry] }),
  });
  renderWithProvider(<RouterProvider router={router} />);
  return router;
}

beforeEach(() => {
  getByIdMock.mockReset();
  createMock.mockReset();
  updateMock.mockReset();
  detectMock.mockReset();
});

describe("AdminLibraryFormPage", () => {
  it("renders the add-library form with its title", async () => {
    detectMock.mockResolvedValue(apiOk([]));

    renderAdminLibraryForm("/admin/libraries/new");

    expect(await screen.findByRole("heading", { name: strings.admin.libraries.add })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.admin.libraries.save })).toBeInTheDocument();
  });

  it("creates a library and navigates back", async () => {
    detectMock.mockResolvedValue(apiOk([]));
    createMock.mockResolvedValue(apiOk(LIBRARY));

    const router = renderAdminLibraryForm("/admin/libraries/new");

    const nameInput = await screen.findByLabelText(strings.admin.libraries.name);
    fireEvent.change(nameInput, { target: { value: "Movies" } });
    fireEvent.change(screen.getByLabelText(strings.admin.libraries.path), { target: { value: "/media/movies" } });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.save }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({ name: "Movies", type: "movie", path: "/media/movies" }),
    );
    await waitFor(() => expect(router.state.location.pathname).toBe("/admin/libraries"));
  });

  it("submits the selected type chip", async () => {
    detectMock.mockResolvedValue(apiOk([]));
    createMock.mockResolvedValue(apiOk(LIBRARY));

    renderAdminLibraryForm("/admin/libraries/new");

    fireEvent.change(await screen.findByLabelText(strings.admin.libraries.name), { target: { value: "Shows" } });
    fireEvent.change(screen.getByLabelText(strings.admin.libraries.path), { target: { value: "/media/tv" } });
    fireEvent.click(screen.getByRole("button", { name: strings.libraryTypes.tv }));
    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.save }));

    await waitFor(() =>
      expect(createMock).toHaveBeenCalledWith({ name: "Shows", type: "tv", path: "/media/tv" }),
    );
  });

  it("seeds the edit form from the loaded row and locks the path once it has content", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARY));
    updateMock.mockResolvedValue(apiOk(LIBRARY));

    const router = renderAdminLibraryForm("/admin/libraries/new?library=lib-1");

    expect(await screen.findByRole("heading", { name: strings.admin.libraries.edit })).toBeInTheDocument();
    const nameInput = screen.getByLabelText<HTMLInputElement>(strings.admin.libraries.name);
    const pathInput = screen.getByLabelText<HTMLInputElement>(strings.admin.libraries.path);
    expect(nameInput.value).toBe("Movies");
    expect(pathInput.value).toBe("/media/movies");
    expect(pathInput).toBeDisabled();
    expect(screen.getByText(strings.admin.libraries.pathLockedNote)).toBeInTheDocument();

    fireEvent.change(nameInput, { target: { value: "Films" } });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.save }));

    await waitFor(() =>
      expect(updateMock).toHaveBeenCalledWith("lib-1", { name: "Films", type: "movie", path: "/media/movies" }),
    );
    await waitFor(() => expect(router.state.location.pathname).toBe("/admin/libraries"));
  });

  it("picks a detected folder into the path field", async () => {
    detectMock.mockResolvedValue(apiOk([{ path: "/media/movies", type: "movie", size_bytes: 100, item_count: 3 }]));
    createMock.mockResolvedValue(apiOk(LIBRARY));

    renderAdminLibraryForm("/admin/libraries/new");

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.libraries.detectFolders }));
    fireEvent.click(await screen.findByRole("button", { name: /\/media\/movies/ }));

    expect(screen.getByLabelText<HTMLInputElement>(strings.admin.libraries.path).value).toBe("/media/movies");
  });

  it("surfaces a create failure inline without leaving the form", async () => {
    detectMock.mockResolvedValue(apiOk([]));
    createMock.mockRejectedValue({ code: "conflict", message: "a library named 'Movies' already exists" });

    renderAdminLibraryForm("/admin/libraries/new");

    fireEvent.change(await screen.findByLabelText(strings.admin.libraries.name), { target: { value: "Movies" } });
    fireEvent.change(screen.getByLabelText(strings.admin.libraries.path), { target: { value: "/media/movies" } });
    fireEvent.click(screen.getByRole("button", { name: strings.admin.libraries.save }));

    expect(await screen.findByRole("alert")).toHaveTextContent("a library named 'Movies' already exists");
    expect(screen.getByRole("button", { name: strings.admin.libraries.save })).toBeInTheDocument();
  });
});
