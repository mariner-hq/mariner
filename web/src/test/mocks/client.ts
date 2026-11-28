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
    jobs: {
      admin: {
        list: { get: vi.fn() },
        summary: { get: vi.fn() },
        getById: { get: vi.fn() },
        runs: { get: vi.fn() },
        cancel: { post: vi.fn() },
        retry: { post: vi.fn() },
      },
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
      scan_schedules: { get: vi.fn() },
      schedule: {
        get: vi.fn(),
        put: vi.fn(),
        delete: vi.fn(),
      },
      trickplay_status: { get: vi.fn() },
    },
    items: {
      getById: { get: vi.fn() },
      technical_info: { get: vi.fn() },
      deleteById: { delete: vi.fn() },
      images: {
        get: vi.fn(),
        select: { put: vi.fn() },
        variant: { getById: { get: vi.fn() } },
      },
      trickplay: {
        get: vi.fn(),
        "sprite.jpg": { get: vi.fn() },
      },
    },
    enrichment: {
      items: {
        enrich: { post: vi.fn() },
      },
    },
    shows: {
      list: { get: vi.fn() },
      getById: { get: vi.fn() },
      seasons: {
        getById: { get: vi.fn() },
        items: { get: vi.fn() },
      },
      enrich: { post: vi.fn() },
    },
    people: {
      list: { get: vi.fn() },
      getById: { get: vi.fn() },
      credits: { get: vi.fn() },
    },
    genres: {
      list: { get: vi.fn() },
      getById: { get: vi.fn() },
      items: { get: vi.fn() },
    },
    browse: {
      list: { post: vi.fn() },
      favorites: { post: vi.fn() },
    },
    favorites: {
      list: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
    },
    home: {
      list: { get: vi.fn() },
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
    playback: {
      continue_watching: { get: vi.fn() },
      items: {
        next_up: { get: vi.fn() },
        playback_state: {
          get: vi.fn(),
          put: vi.fn(),
        },
      },
    },
    party: {
      parties: {
        get: vi.fn(),
        post: vi.fn(),
        chat: { post: vi.fn() },
        control: { post: vi.fn() },
        events: { get: vi.fn() },
        getById: { get: vi.fn() },
        join: { post: vi.fn() },
        leave: { post: vi.fn() },
        ready: { post: vi.fn() },
        start: { post: vi.fn() },
      },
    },
    streaming: {
      items: {
        hls: { get: vi.fn() },
        stream: { get: vi.fn() },
      },
      hls: {
        deleteById: { delete: vi.fn() },
        path: { get: vi.fn() },
      },
    },
    subtitles: {
      items: {
        subtitles: {
          get: vi.fn(),
          getById: { get: vi.fn() },
          search: { get: vi.fn() },
          download: { post: vi.fn() },
          preview: { post: vi.fn() },
        },
      },
    },
    search: { list: { get: vi.fn() } },
    metadata: {
      items: {
        metadata: {
          get: vi.fn(),
          put: vi.fn(),
          delete: vi.fn(),
        },
      },
    },
    system: {
      info: { get: vi.fn() },
      storage: { get: vi.fn() },
    },
    sessions: {
      list: { get: vi.fn(), delete: vi.fn() },
      deleteById: { delete: vi.fn() },
    },
    devices: {
      list: { get: vi.fn() },
      revoke: { post: vi.fn() },
    },
    scheduled_tasks: {
      admin: {
        list: { get: vi.fn(), post: vi.fn() },
        patch: { patch: vi.fn() },
        deleteById: { delete: vi.fn() },
        run: { post: vi.fn() },
        runs: { get: vi.fn() },
        job_kinds: { get: vi.fn() },
      },
    },
    settings: {
      list: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
    },
    backups: {
      list: { get: vi.fn(), post: vi.fn() },
      getById: { get: vi.fn() },
      deleteById: { delete: vi.fn() },
      restore: { post: vi.fn() },
    },
    admin: {
      duplicates: {
        get: vi.fn(),
        resolve: { post: vi.fn() },
        resolved: { get: vi.fn() },
        undo: { post: vi.fn() },
      },
      health: { get: vi.fn() },
      needs_review: { get: vi.fn() },
      metadata: {
        providers: { get: vi.fn() },
        search: { post: vi.fn() },
        apply: { post: vi.fn() },
      },
      shows: {
        metadata: {
          search: { post: vi.fn() },
          apply: { post: vi.fn() },
        },
      },
      trickplay: {
        generate: { post: vi.fn() },
      },
    },
    downloads: {
      list: { get: vi.fn() },
      deleteById: { delete: vi.fn() },
      file: { get: vi.fn() },
      items: {
        download: {
          post: vi.fn(),
          options: { get: vi.fn() },
        },
      },
      admin: {
        list: { get: vi.fn() },
        deleteById: { delete: vi.fn() },
      },
    },
    users: {
      list: { get: vi.fn(), post: vi.fn() },
      getById: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
      libraries: {
        get: vi.fn(),
        put: vi.fn(),
      },
      stats: { get: vi.fn() },
    },
    me: {
      profile: { put: vi.fn() },
      password: { put: vi.fn() },
      preferences: {
        get: vi.fn(),
        deleteById: { delete: vi.fn() },
        update: { put: vi.fn() },
      },
      sessions: {
        get: vi.fn(),
        deleteById: { delete: vi.fn() },
      },
      devices: {
        get: vi.fn(),
        patch: { patch: vi.fn() },
        revoke: { post: vi.fn() },
        merge: { post: vi.fn() },
      },
      stats: { get: vi.fn() },
      theme: { put: vi.fn() },
    },
    share: {
      getById: { get: vi.fn() },
      items: {
        get: vi.fn(),
        getById: { get: vi.fn() },
        stream: { get: vi.fn() },
        technical_info: { get: vi.fn() },
        hls: { get: vi.fn() },
        images: { getById: { get: vi.fn() } },
        subtitles: {
          get: vi.fn(),
          getById: { get: vi.fn() },
        },
      },
      shows: {
        getById: { get: vi.fn() },
        images: { getById: { get: vi.fn() } },
      },
      seasons: {
        items: { get: vi.fn() },
        images: { getById: { get: vi.fn() } },
      },
      hls: {
        deleteById: { delete: vi.fn() },
        path: { get: vi.fn() },
      },
    },
    share_tokens: {
      list: { get: vi.fn(), post: vi.fn() },
      deleteById: { delete: vi.fn() },
      purge: { delete: vi.fn() },
    },
    webhooks: {
      list: { get: vi.fn(), post: vi.fn() },
      deleteById: { delete: vi.fn() },
      test: { post: vi.fn() },
    },
    theme: {
      themes: { get: vi.fn() },
      "boot.js": { get: vi.fn() },
      admin: {
        themes: {
          import: { post: vi.fn() },
          activate: { put: vi.fn() },
          deleteById: { delete: vi.fn() },
          engine: { get: vi.fn(), put: vi.fn() },
        },
      },
    },
    events: {
      activity_feed: { get: vi.fn() },
    },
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

/** Resolve the mock tree from the hoisted `clientRef` used by the standard
 *  `vi.mock("@/lib/client")` block — fails loudly when the mock wasn't
 *  installed, so callers never need a non-null assertion. */
export function createClientMocksFromRef(clientRef: { current: ClientShape | null }) {
  const shape = clientRef.current;
  if (!shape) {
    throw new Error(
      "client mock not initialized — call createClientMockShape() inside vi.mock('@/lib/client') first",
    );
  }
  return createClientMocks(shape);
}
