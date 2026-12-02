/**
 * Seek storm: random-offset HTTP Range reads on direct-play items, plus
 * short-lived HLS sessions started at random playheads (transcode seek path).
 *
 * HLS seeks run sequentially because the server's per-user/global HLS caps
 * default to one transcode slot; hammering session creation in parallel would
 * just measure 503 Busy.
 */

import { TargetError } from '../errors.mjs';
import { sleep, resolveEndAt, hasTimeLeft } from '../timing.mjs';
import { seekOnce } from './hls.mjs';

export const key = 'seek';
export const title = 'Seek storm (range + HLS)';

function pickSeekStart(item, random) {
  const duration = Number(item.tech?.duration_seconds);
  if (Number.isFinite(duration) && duration > 20) {
    return Math.floor(random.range(0, Math.max(1, duration - 10)));
  }
  return Math.floor(random.range(0, 300));
}

async function rangeStorm(ctx, options, endAt, notes) {
  const { client, metrics, items, random, config } = ctx;
  const pool = items.direct;
  if (pool.length === 0) {
    notes.push('seek: no direct-play items — range storm skipped');
    return 0;
  }

  const workers = Math.max(1, Number(options.workers) || 1);
  const rangeBytes = Math.max(
    1,
    Number(options.rangeBytes ?? config.stream.rangeBytes),
  );
  const thinkTimeMs = Math.max(0, Number(options.thinkTimeMs ?? 0));
  let misses = 0;

  await Promise.all(
    Array.from({ length: workers }, async (_, worker) => {
      let sequence = worker;
      while (hasTimeLeft(endAt)) {
        const item = pool[sequence++ % pool.length];
        const size = item.size;
        if (size <= 0) continue;
        const start =
          size > rangeBytes ? random.int(size - rangeBytes + 1) : 0;
        const end = Math.min(size - 1, start + rangeBytes - 1);
        const response = await client.request({
          path: `/api/v1/items/${encodeURIComponent(item.id)}/stream`,
          headers: { range: `bytes=${start}-${end}` },
          maxBodyBytes: rangeBytes + 65_536,
        });
        metrics.observe({
          scenario: key,
          op: 'seek.range',
          result: response,
          expectedStatuses: [200, 206, 416],
        });
        if (response.status === 416) misses += 1;
        if (thinkTimeMs > 0) await sleep(thinkTimeMs);
      }
    }),
  );

  if (misses > 0) {
    notes.push(`seek: ${misses} range request(s) returned 416`);
  }
  return workers;
}

async function hlsSeeks(ctx, options, endAt, notes) {
  const { items, caps, random, runId } = ctx;
  if (!options.hlsSeeksEnabled) {
    notes.push('seek: HLS seek phase disabled by config');
    return 0;
  }
  if (items.hls.length === 0) {
    notes.push('seek: no HLS-eligible item — HLS seek phase skipped');
    return 0;
  }
  if (caps.hlsMaxConcurrent < 1 || caps.hlsMaxPerUser < 1) {
    notes.push('seek: HLS seek phase skipped (server caps allow no session)');
    return 0;
  }

  const requested = Math.max(0, Number(options.hlsSeeks) || 0);
  const gap = Math.max(0, Number(options.hlsSeekGapMs) || 0);
  let completed = 0;
  let busy = 0;

  for (let index = 0; index < requested && hasTimeLeft(endAt); index += 1) {
    const item = items.hls[index % items.hls.length];
    const startSeconds = pickSeekStart(item, random);
    const result = await seekOnce(ctx, {
      scenario: key,
      item,
      startSeconds,
      clientSessionId: `mariner-load-${runId}-seek-${index}`.slice(0, 120),
      endAt,
    });
    completed += 1;
    busy += result.busyRetries;
    if (gap > 0) await sleep(gap);
  }

  if (busy > 0) {
    notes.push(`seek: HLS start 503 Busy ${busy} time(s)`);
  }
  return completed;
}

/**
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  if (ctx.items.direct.length === 0 && ctx.items.hls.length === 0) {
    throw new TargetError('seek scenario has no direct-play or HLS items');
  }

  const endAt = resolveEndAt(options.endAt, options.durationSeconds);
  const notes = [];

  const rangeWorkers = await rangeStorm(ctx, options, endAt, notes);
  const hlsCount = await hlsSeeks(ctx, options, endAt, notes);

  return {
    sessions: rangeWorkers,
    notes: [
      ...notes,
      `seek: ${rangeWorkers} range worker(s), ${hlsCount} HLS seek(s)`,
    ],
  };
}
