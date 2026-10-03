import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { adminUserKeys } from "@/lib/query-keys";
import {
  useAdminUser,
  useAdminUsers,
  useCreateUser,
  useDeleteUser,
  useSetUserLibraries,
  useUpdateUser,
  useUserLibraries,
} from "@/hooks/use-admin-users";
import type { components } from "@/types/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGetMock = mocks("users.list.get");
const getByIdMock = mocks("users.getById.get");
const createMock = mocks("users.list.post");
const updateMock = mocks("users.update.put");
const deleteMock = mocks("users.deleteById.delete");
const librariesGetMock = mocks("users.libraries.get");
const librariesPutMock = mocks("users.libraries.put");

type UserResponse = components["schemas"]["UserResponse"];

const USERS: UserResponse[] = [
  { id: "u-1", username: "alice", display_name: "Alice", is_admin: true, profile: { id: "p-1", display_name: "Alice", kind: "standard", avatar_key: null, max_content_rating: null, created_at: 0, updated_at: 0 }, created_at: 0, updated_at: 0 },
  { id: "u-2", username: "bob", display_name: null, is_admin: false, profile: { id: "p-2", display_name: "bob", kind: "kid", avatar_key: "12", max_content_rating: "PG-13", created_at: 1, updated_at: 1 }, created_at: 1, updated_at: 1 },
];

/** Wrapper exposing the QueryClient so invalidation can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

beforeEach(() => {
  listGetMock.mockReset();
  getByIdMock.mockReset();
  createMock.mockReset();
  updateMock.mockReset();
  deleteMock.mockReset();
  librariesGetMock.mockReset();
  librariesPutMock.mockReset();
});

describe("useAdminUsers", () => {
  it("returns the users from the API", async () => {
    listGetMock.mockResolvedValue(apiOk(USERS));

    const { result } = renderHookWithProvider(() => useAdminUsers());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(USERS);
  });

  it("surfaces an API error instead of returning data", async () => {
    listGetMock.mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "admin only" },
    });

    const { result } = renderHookWithProvider(() => useAdminUsers());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });
});

describe("useAdminUser", () => {
  it("resolves one user by id", async () => {
    getByIdMock.mockResolvedValue(apiOk(USERS[0]));

    const { result } = renderHookWithProvider(() => useAdminUser("u-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(getByIdMock).toHaveBeenCalledWith("u-1");
    expect(result.current.data?.username).toBe("alice");
  });
});

describe("useUserLibraries", () => {
  it("returns the user's library grants", async () => {
    librariesGetMock.mockResolvedValue(apiOk(["lib-1", "lib-2"]));

    const { result } = renderHookWithProvider(() => useUserLibraries("u-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(librariesGetMock).toHaveBeenCalledWith("u-1");
    expect(result.current.data).toEqual(["lib-1", "lib-2"]);
  });
});

describe("useCreateUser", () => {
  it("posts the create body and invalidates the list", async () => {
    createMock.mockResolvedValue(apiOk(USERS[0]));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useCreateUser(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ username: "alice", password: "secret123", display_name: "Alice", is_admin: true });

    expect(createMock).toHaveBeenCalledWith({ username: "alice", password: "secret123", display_name: "Alice", is_admin: true });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: adminUserKeys.all });
  });

  it("surfaces a mutation error", async () => {
    createMock.mockRejectedValue({ code: "unprocessable_entity", message: "username taken" });

    const { result } = renderHookWithProvider(() => useCreateUser());
    act(() => {
      void result.current.mutate({ username: "alice", password: "secret123" });
    });
    await waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.error).toMatchObject({ code: "unprocessable_entity" });
  });
});

describe("useUpdateUser", () => {
  it("puts the id and body and invalidates list and detail", async () => {
    updateMock.mockResolvedValue(apiOk(USERS[0]));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useUpdateUser(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({
      id: "u-1",
      body: { display_name: "Alice", is_admin: true, max_content_rating: "PG-13", pin: null },
    });

    expect(updateMock).toHaveBeenCalledWith("u-1", { display_name: "Alice", is_admin: true, max_content_rating: "PG-13", pin: null });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: adminUserKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: adminUserKeys.detail("u-1") });
  });
});

describe("useSetUserLibraries", () => {
  it("surfaces a failed PUT as an error without invalidating", async () => {
    librariesPutMock.mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "admin only" },
      response: new Response(),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useSetUserLibraries(), { wrapper: createWrapper(queryClient) });
    await expect(result.current.mutateAsync({ id: "u-1", libraryIds: ["lib-1"] })).rejects.toMatchObject({
      code: "forbidden",
    });

    expect(librariesPutMock).toHaveBeenCalledWith("u-1", { library_ids: ["lib-1"] });
    expect(invalidateSpy).not.toHaveBeenCalledWith({ queryKey: adminUserKeys.settings("u-1") });
  });

  it("puts the library ids and invalidates the user's settings", async () => {
    librariesPutMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useSetUserLibraries(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ id: "u-1", libraryIds: ["lib-1"] });

    expect(librariesPutMock).toHaveBeenCalledWith("u-1", { library_ids: ["lib-1"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: adminUserKeys.settings("u-1") });
  });
});

describe("useDeleteUser", () => {
  it("surfaces a failed delete as an error without invalidating", async () => {
    deleteMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "user not found" },
      response: new Response(),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useDeleteUser(), { wrapper: createWrapper(queryClient) });
    await expect(result.current.mutateAsync("u-2")).rejects.toMatchObject({ code: "not_found" });

    expect(deleteMock).toHaveBeenCalledWith("u-2");
    expect(invalidateSpy).not.toHaveBeenCalledWith({ queryKey: adminUserKeys.all });
  });

  it("deletes by id and invalidates the list", async () => {
    deleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useDeleteUser(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("u-2");

    expect(deleteMock).toHaveBeenCalledWith("u-2");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: adminUserKeys.all });
  });
});
