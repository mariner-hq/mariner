import { vi } from "vitest";

/**
 * Client mock shape and accessor.
 *
 *   const { clientRef } = vi.hoisted(() => ({ clientRef: { current: null } }));
 *   vi.mock("@/lib/client", () => {
 *     const shape = createClientMockShape();
 *     clientRef.current = shape;
 *     return { client: shape };
 *   });
 *   const mocks = createClientMocks(clientRef.current!);
 *   mocks("libraries.list.get").mockResolvedValue(apiOk([...]));
 */

/** Fresh vi.fn() tree — call inside vi.mock so vi.fn() runs at the right time. */
export function createClientMockShape() {
  return {
    auth: {
      me: { get: vi.fn() },
      login: { post: vi.fn() },
      logout: { post: vi.fn() },
      register: { post: vi.fn() },
    },
    libraries: {
      list: { get: vi.fn(), post: vi.fn() },
      getById: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
      detect_folders: { get: vi.fn() },
      items: { get: vi.fn() },
      shows: { get: vi.fn() },
      scan: {
        post: vi.fn(),
        cancel: { post: vi.fn() },
      },
    },
    items: {
      getById: { get: vi.fn() },
      technical_info: { get: vi.fn() },
    },
    shows: {
      list: { get: vi.fn() },
      getById: { get: vi.fn() },
      seasons: {
        getById: { get: vi.fn() },
        items: { get: vi.fn() },
      },
    },
    people: {
      getById: { get: vi.fn() },
      credits: { get: vi.fn() },
    },
    genres: {
      getById: { get: vi.fn() },
      items: { get: vi.fn() },
    },
    favorites: {
      list: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
    },
    collections: {
      list: { get: vi.fn(), post: vi.fn() },
      getById: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
      items: {
        get: vi.fn(),
        post: vi.fn(),
        deleteById: { delete: vi.fn() },
        order: { put: vi.fn() },
      },
    },
    smart_playlists: {
      list: { get: vi.fn(), post: vi.fn() },
      getById: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
      items: { get: vi.fn() },
    },
    playback: { continue_watching: { get: vi.fn() } },
    search: { list: { get: vi.fn() } },
  };
}

/** The mock tree's type — mirrors the shape of `createClientMockShape()` so
 *  path lookups stay typed at the leaf. */
type ClientShape = ReturnType<typeof createClientMockShape>;

const pathCache = new Map<string, ReturnType<typeof vi.fn>>();

/** Resolve mock functions by dot-path from the shape returned by createClientMockShape. */
export function createClientMocks(shape: ClientShape) {
  return function resolve(path: string): ReturnType<typeof vi.fn> {
    const cached = pathCache.get(path);
    if (cached) return cached;

    let current: unknown = shape;
    for (const part of path.split(".")) {
      const node = current as Record<string, unknown> | null | undefined;
      current = node?.[part];
    }
    const mock = vi.mocked(current as ReturnType<typeof vi.fn>);
    pathCache.set(path, mock);
    return mock;
  };
}
