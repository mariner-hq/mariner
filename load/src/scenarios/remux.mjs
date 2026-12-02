/**
 * Concurrent remux (Direct Stream) sessions.
 *
 * For each session the harness asks for `container=mp4` plus the source's
 * exact codecs (from `technical-info`), which makes `can_direct_play` false
 * and `can_remux` true. The first GET starts the `-c copy` job; subsequent
 * Range reads follow the growing/finalized fMP4 exactly like the player's
 * finalize poll.
 *
 * Sessions are clamped to `remux.max_concurrent` (the server's semaphore).
 */

import { TargetError } from '../errors.mjs';
import { remuxQuery } from '../remux.mjs';
import { sleep, resolveEndAt, hasTimeLeft } from '../timing.mjs';

export const key = 'remux';
export const title = 'Concurrent remux (Direct Stream)';

/**
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  const { client, metrics, items, caps, random, config, log } = ctx;
  const pool = items.remux;
  if (pool.length === 0) {
    throw new TargetError(
      'no remuxable item found. Remux needs a probed matroska/webm/avi/flv ' +
        'source with h264+aac/mp3, hevc+aac, or av1/vp9+opus. Set items.remux explicitly ' +
        'or add such a file to the reference library.',
    );
  }

  const requested = Math.max(1, Number(options.sessions) || 1);
  const sessions = Math.min(requested, Math.max(1, caps.remuxMaxConcurrent));
  const rangeBytes = Math.max(
    1,
    Number(options.rangeBytes ?? config.stream.rangeBytes),
  );
  const thinkTimeMs = Math.max(0, Number(options.thinkTimeMs ?? 0));
  const anchorStep = Math.max(0, Number(config.stream.remux.anchorStepSeconds) || 0);
  const endAt = resolveEndAt(options.endAt, options.durationSeconds);
  const notes = [];

  if (requested > sessions) {
    notes.push(
      `remux sessions clamped ${requested} → ${sessions} ` +
        `(remux.max_concurrent=${caps.remuxMaxConcurrent}, source: ${caps.source})`,
    );
  }

  await Promise.all(
    Array.from({ length: sessions }, async (_, worker) => {
      const item = pool[worker % pool.length];
      const query = remuxQuery(item.remuxProfile);
      const anchor = worker * anchorStep;
      if (anchor > 0) query.set('start_seconds', String(anchor));
      const path = `/api/v1/items/${encodeURIComponent(item.id)}/stream?${query}`;

      // Probe the serving state first — the player's finalize poll.
      const head = await client.request({ method: 'HEAD', path });
      metrics.observe({
        scenario: key,
        op: 'remux.head',
        result: head,
        expectedStatuses: [200],
      });
      if (String(head.headers?.['x-mariner-serve-mode'] ?? '') === 'transcode') {
        notes.push(
          `remux: item ${item.id} fell back to transcode (remux failed or is not buildable)`,
        );
      }

      // A finalized remux reports its real size; a growing one does not.
      const headSize = Number(head.headers?.['content-length']);
      const rangeSize =
        Number.isFinite(headSize) && headSize > 0 ? headSize : item.size;

      while (hasTimeLeft(endAt)) {
        const size = rangeSize;
        if (size <= 0) break;
        // Mostly read from the head of the (possibly growing) fMP4, with an
        // occasional random seek. The remux path serves growing files without
        // Content-Length, so far-offset probes can legitimately 416.
        const start =
          size > rangeBytes && random.float() < 0.3
            ? random.int(size - rangeBytes + 1)
            : 0;
        const end = Math.min(size - 1, start + rangeBytes - 1);
        const response = await client.request({
          path,
          headers: { range: `bytes=${start}-${end}` },
          maxBodyBytes: rangeBytes + 65_536,
        });
        metrics.observe({
          scenario: key,
          op: 'remux.range',
          result: response,
          expectedStatuses: [200, 206, 416],
        });
        if (thinkTimeMs > 0) await sleep(thinkTimeMs);
      }
    }),
  );

  log.debug(`remux finished with ${sessions} session(s)`);
  return { sessions, notes };
}
