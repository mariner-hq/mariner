/**
 * Job-queue burst.
 *
 * Writes are opt-in (`safety.allowWriteScenarios` / `--allow-writes`) because
 * every accepted request creates a real prepared download on the server.
 *
 * Endpoints used:
 *   POST /api/v1/items/{id}/download      202 → queued preparation job
 *   GET  /api/v1/admin/jobs/summary       queue depth (admin)
 *   GET  /api/v1/downloads                caller's downloads + live state
 *   DELETE /api/v1/downloads/{id}         optional cleanup of what this run made
 *
 * Mariner has no generic "enqueue any job kind" endpoint; downloads are the
 * supported user-facing job producer (scans are admin-triggered per library
 * and deliberately not automated here — see README "API gaps").
 */

import { PolicyError, TargetError } from '../errors.mjs';
import { sleep, hasTimeLeft } from '../timing.mjs';

export const key = 'jobs';
export const title = 'Job queue burst (downloads)';

const SATURATION_STATUSES = [202, 409, 413, 429, 507];

async function readSummary(ctx, op) {
  const response = await ctx.client.request({
    path: '/api/v1/admin/jobs/summary',
  });
  ctx.metrics.observe({
    scenario: key,
    op,
    result: response,
    expectedStatuses: [200],
  });
  return response;
}

/**
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  const { client, metrics, items, config, auth, log } = ctx;
  if (!config.safety.allowWriteScenarios) {
    throw new PolicyError(
      'jobs scenario creates real downloads. Re-run with --allow-writes ' +
        '(or safety.allowWriteScenarios=true) only against an instance you own.',
    );
  }
  const pool = items.download;
  if (pool.length === 0) {
    throw new TargetError(
      'no probed video item available for downloads — probe the library first ' +
        'or set items.direct to probed items',
    );
  }

  const requested = Math.max(1, Number(options.requests) || 1);
  const concurrency = Math.max(
    1,
    Math.min(requested, Number(options.concurrency) || 1),
  );
  const drainTimeoutMs =
    Math.max(1, Number(options.drainTimeoutSeconds) || 120) * 1000;
  const pollIntervalMs = Math.max(
    100,
    Number(options.pollIntervalMs) || 1000,
  );
  const endAt =
    typeof options.endAt === 'number' && Number.isFinite(options.endAt)
      ? options.endAt
      : Number.POSITIVE_INFINITY;
  const notes = [];
  const created = [];
  const statusCounts = new Map();
  let issued = 0;

  if (auth.isAdmin) {
    await readSummary(ctx, 'jobs.summary.before');
  } else {
    notes.push('jobs: caller is not admin — queue summary polling skipped');
  }

  await Promise.all(
    Array.from({ length: concurrency }, async () => {
      while (issued < requested && hasTimeLeft(endAt)) {
        const sequence = issued;
        issued += 1;
        const item = pool[sequence % pool.length];
        const body = {};
        if (options.tier) body.tier = options.tier;
        if (options.videoCodec) body.video_codec = options.videoCodec;

        const response = await client.request({
          method: 'POST',
          path: `/api/v1/items/${encodeURIComponent(item.id)}/download`,
          body,
        });
        metrics.observe({
          scenario: key,
          op: 'jobs.download-request',
          result: response,
          expectedStatuses: SATURATION_STATUSES,
        });
        statusCounts.set(
          response.status,
          (statusCounts.get(response.status) ?? 0) + 1,
        );
        if (response.status === 202 && response.json?.id) {
          created.push(response.json.id);
        }
      }
    }),
  );

  const accepted = created.length;
  if (created.length === 0) {
    notes.push(
      'jobs: no download was accepted — check the item is probed and the per-user quota',
    );
  }

  if (auth.isAdmin && created.length > 0) {
    const drainDeadline = performance.now() + drainTimeoutMs;
    let last = null;
    while (performance.now() < drainDeadline && hasTimeLeft(endAt)) {
      const response = await readSummary(ctx, 'jobs.summary.poll');
      if (response.status === 200 && response.json) {
        last = response.json;
        const outstanding =
          (Number(last.queued) || 0) +
          (Number(last.waiting) || 0) +
          (Number(last.running) || 0);
        if (outstanding === 0) break;
      }
      await sleep(pollIntervalMs);
    }
    if (last) {
      const outstanding =
        (Number(last.queued) || 0) +
        (Number(last.waiting) || 0) +
        (Number(last.running) || 0);
      notes.push(
        `jobs: queue after run — running=${last.running ?? 0} queued=${last.queued ?? 0} ` +
          `waiting=${last.waiting ?? 0} succeeded=${last.succeeded ?? 0} failed=${last.failed ?? 0}` +
          (outstanding > 0 ? ' (drain timeout reached)' : ''),
      );
    }
  }

  const remaining = new Set(created);
  const tally = new Map();
  // Only collect this run's downloads. Bound the scan even under concurrent
  // inserts by other clients; never walk an account's entire history.
  for (let offset = 0; offset < Math.max(created.length, 1); offset += 100) {
    const downloads = await client.request({ path: `/api/v1/downloads?limit=100&offset=${offset}` });
    metrics.observe({
      scenario: key,
      op: 'jobs.downloads',
      result: downloads,
      expectedStatuses: [200],
    });
    if (downloads.status !== 200 || !Array.isArray(downloads.json?.items)) break;
    for (const download of downloads.json.items) {
      if (!remaining.delete(download.id)) continue;
      const status = String(download.status ?? 'unknown');
      tally.set(status, (tally.get(status) ?? 0) + 1);
    }
    if (!downloads.json.has_more || remaining.size === 0) break;
  }
  if (remaining.size) notes.push(`jobs: ${remaining.size} created downloads absent from sampled pages`);
  if (tally.size) {
    notes.push(
      'jobs: downloads from this run by status — ' +
        [...tally.entries()]
          .map(([status, count]) => `${status}=${count}`)
          .join(', '),
    );
  }

  if (options.cleanup && created.length > 0) {
    for (const id of created) {
      const response = await client.request({
        method: 'DELETE',
        path: `/api/v1/downloads/${encodeURIComponent(id)}`,
      });
      metrics.observe({
        scenario: key,
        op: 'jobs.cleanup',
        result: response,
        expectedStatuses: [204, 404],
      });
    }
    notes.push(`jobs: cleaned up ${created.length} download(s) created by this run`);
  }

  const statusSummary = [...statusCounts.entries()]
    .sort((a, b) => a[0] - b[0])
    .map(([status, count]) => `${status}×${count}`)
    .join(', ');
  notes.push(
    `jobs: issued=${issued} accepted=${accepted} statuses=[${statusSummary}]`,
  );

  log.debug(`jobs burst issued ${issued} request(s), ${accepted} accepted`);
  return { sessions: concurrency, notes };
}
