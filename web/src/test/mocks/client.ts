import { vi, type Mock } from "vitest";

/**
 * Mock shape and accessor for `@/lib/client`: build the shape inside `vi.mock`,
 * then resolve leaves by dot-path with `createClientMocks`.
 */

/** Every client method is async and accepts arbitrary arguments. */
export type ApiMock = Mock<(...args: never[]) => Promise<unknown>>;

const apiFn = () => vi.fn<(...args: never[]) => Promise<unknown>>();

/** Fresh mock tree — call inside vi.mock so the mocks run at the right time. */
export function createClientMockShape() {
  return {
    auth: {
      device: { approve: { post: apiFn() } },
      me: { get: apiFn() },
      login: { post: apiFn() },
      logout: { post: apiFn() },
      register: { post: apiFn() },
      registration_status: { get: apiFn() },
    },
    jobs: {
      admin: {
        list: { get: apiFn() },
        summary: { get: apiFn() },
        getById: { get: apiFn() },
        runs: { get: apiFn() },
        cancel: { post: apiFn() },
        retry: { post: apiFn() },
      },
    },
    libraries: {
      list: { get: apiFn(), post: apiFn() },
      getById: { get: apiFn() },
      update: { put: apiFn() },
      deleteById: { delete: apiFn() },
      detect_folders: { get: apiFn() },
      items: { get: apiFn() },
      shows: { get: apiFn() },
      scan: {
        post: apiFn(),
        cancel: { post: apiFn() },
      },
      scan_schedules: { get: apiFn() },
      schedule: {
        get: apiFn(),
        put: apiFn(),
        delete: apiFn(),
      },
      trickplay_status: { get: apiFn() },
    },
    items: {
      getById: { get: apiFn() },
      technical_info: { get: apiFn() },
      related: { get: apiFn() },
      deleteById: { delete: apiFn() },
      images: {
        get: apiFn(),
        select: { put: apiFn() },
        variant: { getById: { get: apiFn() } },
      },
      trickplay: {
        get: apiFn(),
        "sprite.jpg": { get: apiFn() },
      },
    },
    enrichment: {
      admin: {
        list: { post: apiFn() },
        pending: { get: apiFn() },
        preview: { post: apiFn() },
      },
      items: {
        enrich: { post: apiFn() },
      },
    },
    shows: {
      list: { get: apiFn() },
      related: { get: apiFn() },
      getById: { get: apiFn() },
      seasons: {
        get: apiFn(),
        getById: { get: apiFn() },
        items: { get: apiFn() },
      },
      enrich: { post: apiFn() },
    },
    people: {
      list: { get: apiFn() },
      getById: { get: apiFn() },
      credits: { get: apiFn() },
    },
    genres: {
      list: { get: apiFn() },
      getById: { get: apiFn() },
      items: { get: apiFn() },
    },
    browse: {
      list: { post: apiFn() },
      favorites: { post: apiFn() },
    },
    favorites: {
      list: { get: apiFn() },
      update: { put: apiFn() },
      deleteById: { delete: apiFn() },
    },
    music: {
      albums: { getById: { get: apiFn() }, items: { get: apiFn() } },
      artists: { get: apiFn(), page: { get: apiFn() }, getById: { get: apiFn() } },
    },
    home: {
      list: { get: apiFn() },
    },
    collections: {
      list: { get: apiFn(), post: apiFn() },
      getById: { get: apiFn() },
      update: { put: apiFn() },
      deleteById: { delete: apiFn() },
      items: {
        get: apiFn(),
        post: apiFn(),
        deleteById: { delete: apiFn() },
        order: { put: apiFn() },
      },
    },
    smart_playlists: {
      list: { get: apiFn(), post: apiFn() },
      getById: { get: apiFn() },
      update: { put: apiFn() },
      deleteById: { delete: apiFn() },
      items: { get: apiFn() },
    },
    playback: {
      continue_watching: { get: apiFn() },
      playback_sync: { snapshots: { post: apiFn() } },
      items: {
        next_up: { get: apiFn() },
        previous_episode: { get: apiFn() },
        playback_sync: { get: apiFn(), post: apiFn(), put: apiFn() },
        playback_state: {
          get: apiFn(),
          put: apiFn(),
        },
      },
    },
    party: {
      parties: {
        get: apiFn(),
        post: apiFn(),
        chat: { post: apiFn() },
        control: { post: apiFn() },
        events: { get: apiFn() },
        getById: { get: apiFn() },
        join: { post: apiFn() },
        leave: { post: apiFn() },
        ready: { post: apiFn() },
        start: { post: apiFn() },
      },
    },
    streaming: {
      items: {
        hls: { get: apiFn() },
        stream: { get: apiFn() },
      },
      hls: {
        deleteById: { delete: apiFn() },
        path: { get: apiFn() },
      },
    },
    subtitles: {
      items: {
        subtitles: {
          get: apiFn(),
          getById: { get: apiFn() },
          search: { get: apiFn() },
          download: { post: apiFn() },
          preview: { post: apiFn() },
        },
      },
    },
    search: { list: { get: apiFn() } },
    metadata: {
      items: {
        metadata: {
          get: apiFn(),
          put: apiFn(),
          delete: apiFn(),
        },
      },
    },
    system: {
      info: { get: apiFn() },
      storage: { get: apiFn() },
    },
    sessions: {
      page: { get: apiFn() },
      list: { get: apiFn(), delete: apiFn() },
      deleteById: { delete: apiFn() },
    },
    devices: {
      list: { get: apiFn() },
      revoke: { post: apiFn() },
    },
    scheduled_tasks: {
      admin: {
        list: { get: apiFn(), post: apiFn() },
        patch: { patch: apiFn() },
        deleteById: { delete: apiFn() },
        run: { post: apiFn() },
        runs: { get: apiFn() },
        job_kinds: { get: apiFn() },
      },
    },
    settings: {
      list: { get: apiFn() },
      update: { put: apiFn() },
      deleteById: { delete: apiFn() },
      providers: {
        validate: { post: apiFn() },
      },
    },
    backups: {
      list: { get: apiFn(), post: apiFn() },
      getById: { get: apiFn() },
      deleteById: { delete: apiFn() },
      restore: { post: apiFn() },
    },
    admin: {
      setup: { get: apiFn(), put: apiFn() },
      duplicates: {
        get: apiFn(),
        resolve: { post: apiFn() },
        resolved: { get: apiFn() },
        undo: { post: apiFn() },
      },
      health: { get: apiFn() },
      needs_review: { get: apiFn() },
      metadata: {
        providers: { get: apiFn() },
        search: { post: apiFn() },
        apply: { post: apiFn() },
      },
      shows: {
        metadata: {
          search: { post: apiFn() },
          apply: { post: apiFn() },
        },
      },
      trickplay: {
        generate: { post: apiFn() },
      },
    },
    downloads: {
      page: { get: apiFn() },
      list: { get: apiFn() },
      deleteById: { delete: apiFn() },
      file: { get: apiFn() },
      items: {
        download: {
          post: apiFn(),
          options: { get: apiFn() },
        },
      },
      admin: {
        page: { get: apiFn() },
        list: { get: apiFn() },
        deleteById: { delete: apiFn() },
      },
    },
    users: {
      list: { get: apiFn(), post: apiFn() },
      getById: { get: apiFn() },
      update: { put: apiFn() },
      deleteById: { delete: apiFn() },
      libraries: {
        get: apiFn(),
        put: apiFn(),
      },
      stats: { get: apiFn() },
    },
    me: {
      profile: { put: apiFn() },
      password: { put: apiFn() },
      preferences: {
        get: apiFn(),
        deleteById: { delete: apiFn() },
        update: { put: apiFn() },
      },
      sessions: {
        get: apiFn(),
        delete: apiFn(),
        deleteById: { delete: apiFn() },
      },
      devices: {
        get: apiFn(),
        patch: { patch: apiFn() },
        revoke: { post: apiFn() },
        merge: { post: apiFn() },
      },
      stats: { get: apiFn() },
      theme: { put: apiFn() },
    },
    share: {
      getById: { get: apiFn() },
      items: {
        get: apiFn(),
        getById: { get: apiFn() },
        stream: { get: apiFn() },
        technical_info: { get: apiFn() },
        hls: { get: apiFn() },
        images: { getById: { get: apiFn() } },
        subtitles: {
          get: apiFn(),
          getById: { get: apiFn() },
        },
      },
      shows: {
        getById: { get: apiFn() },
        images: { getById: { get: apiFn() } },
      },
      seasons: {
        items: { get: apiFn() },
        images: { getById: { get: apiFn() } },
      },
      hls: {
        deleteById: { delete: apiFn() },
        path: { get: apiFn() },
      },
    },
    share_tokens: {
      list: { get: apiFn(), post: apiFn() },
      deleteById: { delete: apiFn() },
      purge: { delete: apiFn() },
    },
    webhooks: {
      list: { get: apiFn(), post: apiFn() },
      deleteById: { delete: apiFn() },
      test: { post: apiFn() },
    },
    locale: {
      "boot.js": { get: apiFn() },
    },
    theme: {
      themes: { get: apiFn() },
      "boot.js": { get: apiFn() },
      admin: {
        themes: {
          import: { post: apiFn() },
          activate: { put: apiFn() },
          deleteById: { delete: apiFn() },
          engine: { get: apiFn(), put: apiFn() },
        },
      },
    },
    events: {
      activity_feed: { get: apiFn() },
    },
  };
}

/** Mirrors the shape of `createClientMockShape()` so path lookups stay typed. */
type ClientShape = ReturnType<typeof createClientMockShape>;

const pathCache = new Map<string, ApiMock>();

export function createClientMocks(shape: ClientShape) {
  return function resolve(path: string): ApiMock {
    const cached = pathCache.get(path);
    if (cached) return cached;

    let current: unknown = shape;
    for (const part of path.split(".")) {
      const node = current as Record<string, unknown> | null | undefined;
      current = node?.[part];
    }
    const mock = vi.mocked(current as ApiMock);
    pathCache.set(path, mock);
    return mock;
  };
}

/** Resolve from the hoisted `clientRef`; fails loudly when the mock wasn't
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
