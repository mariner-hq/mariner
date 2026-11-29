/**
 * Library/item discovery.
 *
 * Enumerates the viewer's libraries, flattens movie/music entries and TV
 * episode subtrees into a single item pool, then probes up to
 * `discovery.probeItems` video items (`GET /items/{id}/technical-info`) so the
 * remux and HLS targets are chosen from real container/codec data rather than
 * a filename guess.
 *
 * Preflight traffic is intentionally excluded from the scenario metrics.
 */

import { remuxProfileFor } from './remux.mjs';
import { SetupError } from './errors.mjs';

const PAGE_LIMIT = 100; // the API clamps `limit` to 1..100

function basename(filePath) {
  if (!filePath) return null;
  const parts = String(filePath).split(/[\\/]/);
  return parts[parts.length - 1] || null;
}

function flattenEntry(entry) {
  if (!entry || typeof entry !== 'object') return [];
  if (entry.kind === 'tv') {
    return (entry.seasons ?? []).flatMap((season) => season.episodes ?? []);
  }
  if (entry.kind === 'movie' || entry.kind === 'music') {
    return entry.item ? [entry.item] : [];
  }
  return [];
}

function toItem(raw, kind) {
  return {
    id: raw.id,
    title: raw.title ?? basename(raw.path) ?? raw.id,
    path: raw.path ?? '',
    size: Number(raw.size) || 0,
    libraryId: raw.library_id ?? null,
    albumId: raw.album_id ?? null,
    kind,
    tech: null,
    remuxProfile: null,
  };
}

async function fetchItemsForLibrary(client, library, config, log) {
  const collected = [];
  const seen = new Set();
  let offset = 0;
  let entriesSeen = 0;
  const cap = config.discovery.maxItemsPerLibrary;
  const pageSize = Math.min(PAGE_LIMIT, config.discovery.pageSize);

  while (collected.length < cap && entriesSeen < config.discovery.maxItemsPerLibrary) {
    const query = new URLSearchParams({
      offset: String(offset),
      limit: String(pageSize),
      sort: 'title',
    });
    const response = await client.request({
      path: `/api/v1/libraries/${encodeURIComponent(library.id)}/items?${query}`,
    });
    if (response.status !== 200) {
      log.warn(
        `library "${library.name}" items returned ${response.status}; skipping it`,
      );
      break;
    }
    const page = response.json ?? {};
    const entries = Array.isArray(page.items) ? page.items : [];
    if (entries.length === 0) break;

    for (const entry of entries) {
      entriesSeen += 1;
      for (const raw of flattenEntry(entry)) {
        if (!raw?.id || seen.has(raw.id)) continue;
        seen.add(raw.id);
        collected.push(toItem(raw, entry.kind ?? 'unknown'));
        if (collected.length >= cap) break;
      }
      if (collected.length >= cap) break;
    }

    offset += entries.length;
    const total = Number(page.total);
    if (Number.isFinite(total) && offset >= total) break;
    if (entries.length < pageSize) break;
  }

  return collected;
}

async function fetchItemDetail(client, id) {
  const response = await client.request({
    path: `/api/v1/items/${encodeURIComponent(id)}`,
  });
  if (response.status !== 200 || !response.json?.id) {
    throw new SetupError(
      `configured item ${id} could not be loaded (status ${response.status})`,
    );
  }
  return toItem(response.json, 'configured');
}

async function fetchTechnicalInfo(client, id) {
  const response = await client.request({
    path: `/api/v1/items/${encodeURIComponent(id)}/technical-info`,
  });
  if (response.status !== 200) return null;
  return response.json?.summary ?? null;
}

function dedupeById(items) {
  const map = new Map();
  for (const item of items) {
    if (!item?.id) continue;
    map.set(item.id, item);
  }
  return [...map.values()];
}

/**
 * @param {{
 *   client: import('./http-client.mjs').HttpClient,
 *   config: object,
 *   log: ReturnType<typeof import('./log.mjs').createLogger>,
 * }} input
 */
export async function discover({ client, config, log }) {
  const explicitIds = dedupeById(
    [
      ...config.items.direct,
      ...config.items.remux,
      ...config.items.hls,
      ...config.items.detail,
    ].map((id) => ({ id })),
  ).map((item) => item.id);

  const explicitSet = new Set(explicitIds);
  const explicitItems = new Map();
  for (const id of explicitIds) {
    explicitItems.set(id, await fetchItemDetail(client, id));
  }

  let libraries = [];
  let autoItems = [];

  if (config.discovery.explicitOnly) {
    log.info('discovery.explicitOnly=true — using only the configured item ids');
  } else {
    const librariesResponse = await client.request({ path: '/api/v1/libraries' });
    if (librariesResponse.status !== 200 || !Array.isArray(librariesResponse.json)) {
      throw new SetupError(
        `GET /api/v1/libraries failed (status ${librariesResponse.status})`,
      );
    }
    const wantedTypes = new Set(config.discovery.libraryTypes);
    libraries = librariesResponse.json
      .filter((library) => wantedTypes.has(library.type))
      .slice(0, config.discovery.maxLibraries);

    for (const library of libraries) {
      const items = await fetchItemsForLibrary(client, library, config, log);
      autoItems.push(...items);
      log.debug(
        `library "${library.name}" (${library.type}): ${items.length} items collected`,
      );
    }
  }

  const all = dedupeById([...explicitItems.values(), ...autoItems]);
  const videoItems = all.filter(
    (item) => item.albumId === null && item.size > 0,
  );

  // Probe explicit video items plus a deterministic slice of auto items.
  const probeTargets = dedupeById([
    ...[...explicitItems.values()].filter((item) => item.albumId === null),
    ...videoItems
      .filter((item) => !explicitSet.has(item.id))
      .sort((a, b) => a.id.localeCompare(b.id))
      .slice(0, config.discovery.probeItems),
  ]);

  for (const item of probeTargets) {
    item.tech = await fetchTechnicalInfo(client, item.id);
    item.remuxProfile = remuxProfileFor(item.tech);
  }

  let directPool = videoItems;
  let remuxPool = videoItems.filter((item) => item.remuxProfile);
  let hlsPool = videoItems.filter(
    (item) =>
      item.tech &&
      Number(item.tech.resolution_height) >= config.discovery.minHlsHeight,
  );
  let downloadPool = videoItems.filter((item) => item.tech);
  let detailPool = all;

  if (config.items.direct.length > 0) {
    directPool = config.items.direct
      .map((id) => explicitItems.get(id))
      .filter((item) => item && item.size > 0);
    if (directPool.length === 0) {
      throw new SetupError(
        'items.direct was set but none of those items has a known non-zero size',
      );
    }
  }

  if (config.items.remux.length > 0) {
    remuxPool = config.items.remux
      .map((id) => explicitItems.get(id))
      .filter(Boolean);
    const notRemuxable = remuxPool.filter((item) => !item.remuxProfile);
    if (notRemuxable.length > 0) {
      throw new SetupError(
        `items.remux contains item(s) that cannot be remuxed: ` +
          notRemuxable.map((item) => item.id).join(', ') +
          ' (need a probed matroska/webm/avi/flv source with h264+aac/mp3, hevc+aac, or av1/vp9+opus)',
      );
    }
  }

  if (config.items.hls.length > 0) {
    hlsPool = config.items.hls
      .map((id) => explicitItems.get(id))
      .filter(Boolean);
    if (hlsPool.length === 0) {
      throw new SetupError('items.hls was set but none of those items could be loaded');
    }
  }

  if (config.items.detail.length > 0) {
    detailPool = config.items.detail
      .map((id) => explicitItems.get(id))
      .filter(Boolean);
  }

  const counts = {
    libraries: libraries.length,
    all: all.length,
    video: videoItems.length,
    probed: all.filter((item) => item.tech).length,
    direct: directPool.length,
    remux: remuxPool.length,
    hls: hlsPool.length,
    download: downloadPool.length,
    detail: detailPool.length,
  };

  if (counts.video === 0) {
    throw new SetupError(
      'no video items discovered. Point the harness at a Mariner instance with a ' +
        'populated movie/TV library, or set items.* in the config.',
    );
  }

  return {
    libraries: libraries.map((library) => ({
      id: library.id,
      name: library.name,
      type: library.type,
      items: Number(library.item_count) || 0,
    })),
    items: {
      all,
      video: videoItems,
      direct: directPool,
      remux: remuxPool,
      hls: hlsPool,
      download: downloadPool,
      detail: detailPool,
    },
    counts,
  };
}
