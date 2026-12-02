/**
 * Search listings.
 *
 * `GET /api/v1/search?q=…` drives the FTS path; terms are cycled
 * deterministically across workers.
 */

import { sleep, resolveEndAt, hasTimeLeft } from '../timing.mjs';

export const key = 'search';
export const title = 'Search listings';

/**
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  const { client, metrics, config } = ctx;
  const terms = config.search.terms;
  if (terms.length === 0) {
    return { sessions: 0, notes: ['search: no terms configured'] };
  }

  const workers = Math.max(1, Number(options.workers) || 1);
  const limit = Math.max(1, Math.min(100, Number(config.search.limit) || 25));
  const thinkTimeMs = Math.max(0, Number(options.thinkTimeMs ?? 10));
  const endAt = resolveEndAt(options.endAt, options.durationSeconds);

  await Promise.all(
    Array.from({ length: workers }, async (_, worker) => {
      let index = worker;
      while (hasTimeLeft(endAt)) {
        const term = terms[index++ % terms.length];
        const query = new URLSearchParams({
          q: term,
          limit: String(limit),
        });
        const response = await client.request({
          path: `/api/v1/search?${query}`,
        });
        metrics.observe({
          scenario: key,
          op: 'search.query',
          result: response,
          expectedStatuses: [200],
        });
        if (thinkTimeMs > 0) await sleep(thinkTimeMs);
      }
    }),
  );

  return { sessions: workers, notes: [] };
}
