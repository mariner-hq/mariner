/**
 * Concurrent direct play.
 *
 * No `container`/codec params → the server's decision layer picks Direct and
 * serves the original file bytes. Each worker is one playback session driving
 * back-to-back HTTP Range reads (the same read path a player exercises while
 * buffering/seeking).
 */

import { TargetError } from '../errors.mjs';
import { sleep, resolveEndAt, hasTimeLeft } from '../timing.mjs';

export const key = 'direct';
export const title = 'Concurrent direct play';

function clampSessions(requested) {
  if (!Number.isInteger(requested) || requested < 1) return 1;
  return Math.min(requested, 256);
}

/**
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  const { client, metrics, items, random, log } = ctx;
  const pool = items.direct;
  if (pool.length === 0) {
    throw new TargetError(
      'no direct-play items discovered — populate a library or set items.direct',
    );
  }

  const sessions = clampSessions(options.sessions);
  const rangeBytes = Math.max(
    1,
    Number(options.rangeBytes ?? ctx.config.stream.rangeBytes),
  );
  const thinkTimeMs = Math.max(0, Number(options.thinkTimeMs ?? 0));
  const endAt = resolveEndAt(options.endAt, options.durationSeconds);
  const notes = [];
  let rangeMisses = 0;

  await Promise.all(
    Array.from({ length: sessions }, async (_, worker) => {
      let sequence = worker;
      while (hasTimeLeft(endAt)) {
        const item = pool[sequence++ % pool.length];
        const size = item.size;
        if (size <= 0) continue;

        let start = 0;
        if (size > rangeBytes) {
          start = random.int(size - rangeBytes + 1);
        }
        const end = Math.min(size - 1, start + rangeBytes - 1);

        const response = await client.request({
          path: `/api/v1/items/${encodeURIComponent(item.id)}/stream`,
          headers: { range: `bytes=${start}-${end}` },
          maxBodyBytes: rangeBytes + 65_536,
        });
        metrics.observe({
          scenario: key,
          op: 'direct.range',
          result: response,
          expectedStatuses: [200, 206, 416],
        });
        if (response.status === 416) rangeMisses += 1;

        if (thinkTimeMs > 0) await sleep(thinkTimeMs);
      }
    }),
  );

  if (rangeMisses > 0) {
    notes.push(
      `${rangeMisses} range request(s) returned 416 — item sizes in the DB may be stale`,
    );
  }
  log.debug(`direct play finished with ${sessions} session(s)`);
  return { sessions, notes };
}
