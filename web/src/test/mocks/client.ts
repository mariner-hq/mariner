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
    favorites: { list: { get: vi.fn() } },
    playback: { continue_watching: { get: vi.fn() } },
  };
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type ClientShape = any;

const pathCache = new Map<string, ReturnType<typeof vi.fn>>();

/** Resolve mock functions by dot-path from the shape returned by createClientMockShape. */
export function createClientMocks(shape: ClientShape) {
  return function resolve(path: string): ReturnType<typeof vi.fn> {
    const cached = pathCache.get(path);
    if (cached) return cached;

    const parts = path.split(".");
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    let current: any = shape;
    for (const part of parts) {
      current = current?.[part];
    }
    const mock = vi.mocked(current as ReturnType<typeof vi.fn>);
    pathCache.set(path, mock);
    return mock;
  };
}
