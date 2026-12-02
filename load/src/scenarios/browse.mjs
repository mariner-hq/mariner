/**
 * Browse + item-detail listings.
 *
 * A deterministic rotation across the read surfaces the web client drives:
 * home, compound browse, library listing, item detail, favorites, genres,
 * people, and continue-watching.
 */

import { sleep, resolveEndAt, hasTimeLeft } from '../timing.mjs';

export const key = 'browse';
export const title = 'Browse / detail listings';

function buildOperations(ctx, options) {
  const { items, config } = ctx;
  const limit = Math.max(1, Math.min(100, Number(config.browse.limit) || 50));
  const sorts = config.browse.sorts;
  const operations = [];

  const push = (op, request, expectedStatuses = [200]) =>
    operations.push({ op, request, expectedStatuses });

  push('browse.home', { path: '/api/v1/home' });

  push('browse.all', {
    method: 'POST',
    path: '/api/v1/browse',
    body: { scope: { kind: 'all' }, sorts, limit, offset: 0 },
  });

  push('browse.favorites', {
    method: 'POST',
    path: '/api/v1/browse/favorites',
    body: { scope: { kind: 'favorites' }, sorts, limit, offset: 0 },
  });

  for (const library of ctx.libraries) {
    push('browse.library', {
      method: 'POST',
      path: '/api/v1/browse',
      body: {
        scope: { kind: 'library', id: library.id },
        sorts,
        limit,
        offset: 0,
      },
    });
    push('browse.library-items', {
      path:
        `/api/v1/libraries/${encodeURIComponent(library.id)}/items?` +
        new URLSearchParams({
          offset: String(options.offset ?? 0),
          limit: String(limit),
          sort: 'title',
        }),
    });
  }

  if (items.detail.length > 0) {
    push('browse.item-detail', { path: '' });
  }

  push('browse.continue-watching', { path: '/api/v1/continue-watching' });
  push('browse.genres', { path: '/api/v1/genres' });
  push('browse.people', {
    path: `/api/v1/people?limit=${limit}`,
  });

  if (config.search.terms.length > 0) {
    push('browse.search', {
      path:
        '/api/v1/search?' +
        new URLSearchParams({
          q: config.search.terms[0],
          limit: String(Math.min(limit, config.search.limit)),
        }),
    });
  }

  return operations;
}

/**
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  const { client, metrics, items, random } = ctx;
  const operations = buildOperations(ctx, options);
  if (operations.length === 0) {
    return { sessions: 0, notes: ['browse: no operations available'] };
  }

  const workers = Math.max(1, Number(options.workers) || 1);
  const thinkTimeMs = Math.max(0, Number(options.thinkTimeMs ?? 10));
  const endAt = resolveEndAt(
    options.endAt,
    options.durationSeconds ?? ctx.config.scenarios.browse.durationSeconds,
  );

  await Promise.all(
    Array.from({ length: workers }, async (_, worker) => {
      let index = (worker + random.int(operations.length)) % operations.length;
      while (hasTimeLeft(endAt)) {
        const operation = operations[index++ % operations.length];
        let request;
        if (operation.op === 'browse.item-detail') {
          const item = items.detail[random.int(items.detail.length)];
          request = {
            path: `/api/v1/items/${encodeURIComponent(item.id)}`,
          };
        } else {
          request = operation.request;
        }

        const response = await client.request(request);
        metrics.observe({
          scenario: key,
          op: operation.op,
          result: response,
          expectedStatuses: operation.expectedStatuses,
        });
        if (thinkTimeMs > 0) await sleep(thinkTimeMs);
      }
    }),
  );

  return { sessions: workers, notes: [] };
}
