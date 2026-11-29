/**
 * HLS sessions: start → poll master → fetch variant playlist → fetch segments
 * → stop.
 *
 * Sessions are clamped to the server's HLS caps. A `503 Busy` on start is
 * treated as saturation, not an error — the harness retries until its start
 * window closes. Raw request status is still in the summary.
 */

import { TargetError, HttpError } from '../errors.mjs';
import {
  playlistUris,
  playlistChildren,
  segmentChildren,
} from '../hls-playlist.mjs';
import { sleep, hasTimeLeft, resolveEndAt } from '../timing.mjs';

export const key = 'hls';
export const title = 'HLS transcode sessions';

function opName(prefix, name) {
  return prefix ? `${prefix}.${name}` : name;
}

function startWindowMs(config) {
  return config.stream.hls.masterTimeoutMs;
}

function uniqueClientSessionId(runId, label, worker) {
  // The server caps client_session_id at 128 bytes.
  return `mariner-load-${runId}-${label}-${worker}`.slice(0, 120);
}

async function startSession(client, metrics, { scenario, prefix, item, clientSessionId, startSeconds }) {
  const query = new URLSearchParams({ client_session_id: clientSessionId });
  if (startSeconds > 0) query.set('start_seconds', String(startSeconds));

  const path = `/api/v1/items/${encodeURIComponent(item.id)}/hls?${query}`;
  const response = await client.request({ path });
  metrics.observe({
    scenario,
    op: opName(prefix, 'start'),
    result: response,
    expectedStatuses: [200, 503],
  });

  if (
    response.status === 200 &&
    response.json?.session_id &&
    response.json?.master_playlist_url
  ) {
    return {
      sessionId: response.json.session_id,
      masterUrl: new URL(
        response.json.master_playlist_url,
        `${client.baseUrl}/`,
      ).toString(),
    };
  }
  if (response.status === 503) return { busy: true };

  throw new HttpError(
    'GET',
    path,
    response.status,
    response.json?.message ?? response.text?.slice(0, 200),
  );
}

async function waitForMaster(client, metrics, { scenario, prefix, masterUrl, endAt, config }) {
  const deadline = Math.min(
    endAt,
    performance.now() + startWindowMs(config),
  );
  while (hasTimeLeft(deadline)) {
    const response = await client.request({ url: masterUrl });
    metrics.observe({
      scenario,
      op: opName(prefix, 'master'),
      result: response,
      expectedStatuses: [200, 404, 503],
    });
    if (response.status === 200 && typeof response.text === 'string') {
      return response.text;
    }
    if (response.status === 404 || response.status === 503) {
      await sleep(config.stream.hls.playlistPollMs);
      continue;
    }
    throw new HttpError(
      'GET',
      masterUrl,
      response.status,
      response.json?.message,
    );
  }
  return null;
}

function pickVariant(masterText, masterUrl, variantIndex) {
  const variants = playlistChildren(playlistUris(masterText, masterUrl));
  if (variants.length === 0) {
    throw new TargetError('HLS master playlist has no variant playlists');
  }
  const index = Math.min(Math.max(0, variantIndex), variants.length - 1);
  return variants[index];
}

async function endSession(client, metrics, { scenario, prefix, sessionId }) {
  const path = `/api/v1/hls/${encodeURIComponent(sessionId)}`;
  const response = await client.request({ method: 'DELETE', path });
  metrics.observe({
    scenario,
    op: opName(prefix, 'stop'),
    result: response,
    expectedStatuses: [204, 404],
  });
}

async function playback(ctx, { variantUrl, endAt, seen }) {
  const { client, metrics, config } = ctx;
  const { playlistPollMs, segmentRequestsPerPoll } = config.stream.hls;
  let fetched = 0;

  while (hasTimeLeft(endAt)) {
    const playlist = await client.request({ url: variantUrl });
    metrics.observe({
      scenario: key,
      op: 'playlist',
      result: playlist,
      expectedStatuses: [200, 404],
    });
    if (playlist.status === 200 && typeof playlist.text === 'string') {
      const segments = segmentChildren(playlistUris(playlist.text, variantUrl));
      const unseen = segments.filter((url) => !seen.has(url));
      const batch = unseen.slice(-Math.max(1, segmentRequestsPerPoll));
      for (const segmentUrl of batch) {
        if (!hasTimeLeft(endAt)) break;
        const segment = await client.request({
          url: segmentUrl,
          maxBodyBytes: config.timeouts.maxBodyBytes,
        });
        metrics.observe({
          scenario: key,
          op: 'segment',
          result: segment,
          expectedStatuses: [200],
        });
        seen.add(segmentUrl);
        fetched += 1;
      }
    }
    await sleep(playlistPollMs);
  }
  return fetched;
}

async function runOneSession(ctx, options, item, worker, endAt) {
  const { client, metrics, config, runId } = ctx;
  const clientSessionId = uniqueClientSessionId(runId, 'hls', worker);
  const startSeconds = Math.max(0, Number(options.startSeconds) || 0);
  const startDeadline = Math.min(
    endAt,
    performance.now() + startWindowMs(config),
  );

  let session = null;
  let busyRetries = 0;
  while (!session && hasTimeLeft(startDeadline)) {
    const result = await startSession(client, metrics, {
      scenario: key,
      prefix: '',
      item,
      clientSessionId,
      startSeconds,
    });
    if (!result.busy) {
      session = result;
    } else {
      busyRetries += 1;
      await sleep(config.stream.hls.busyRetryMs);
    }
  }

  if (!session) {
    throw new TargetError(
      `HLS session for item ${item.id} did not start within ` +
        `${startWindowMs(config)} ms (503 Busy ${busyRetries} time(s) — ` +
        'another user may hold the transcode slot)',
    );
  }

  let fetchedSegments = 0;
  try {
    const master = await waitForMaster(client, metrics, {
      scenario: key,
      prefix: '',
      masterUrl: session.masterUrl,
      endAt,
      config,
    });
    if (!master) {
      throw new TargetError(
        `HLS master playlist was not ready within ${startWindowMs(config)} ms for item ${item.id}`,
      );
    }
    const variantUrl = pickVariant(
      master,
      session.masterUrl,
      config.stream.hls.variantIndex,
    );
    fetchedSegments = await playback(ctx, {
      variantUrl,
      endAt,
      seen: new Set(),
    });
  } finally {
    await endSession(client, metrics, {
      scenario: key,
      prefix: '',
      sessionId: session.sessionId,
    });
  }

  return { busyRetries, fetchedSegments };
}

/**
 * Full concurrent HLS scenario.
 * @param {object} ctx
 * @param {object} options
 */
export async function run(ctx, options) {
  const { metrics, items, caps, log } = ctx;
  const pool = items.hls;
  if (pool.length === 0) {
    throw new TargetError(
      'no HLS-eligible item found (need a probed video item at or above ' +
        `discovery.minHlsHeight=${ctx.config.discovery.minHlsHeight}); ` +
        'set items.hls explicitly or probe the library first',
    );
  }

  const requested = Math.max(1, Number(options.sessions) || 1);
  const cap = Math.min(caps.hlsMaxConcurrent, caps.hlsMaxPerUser);
  const sessions = Math.max(1, Math.min(requested, cap));
  const endAt = resolveEndAt(options.endAt, options.durationSeconds);
  const notes = [];

  if (requested > sessions) {
    notes.push(
      `HLS sessions clamped ${requested} → ${sessions} ` +
        `(hls.max_concurrent_sessions=${caps.hlsMaxConcurrent}, ` +
        `hls.max_sessions_per_user=${caps.hlsMaxPerUser}, source: ${caps.source})`,
    );
  }

  const results = await Promise.allSettled(
    Array.from({ length: sessions }, (_, worker) =>
      runOneSession(ctx, options, pool[worker % pool.length], worker, endAt),
    ),
  );
  const fulfilled = results.filter((result) => result.status === 'fulfilled');
  const rejected = results.filter((result) => result.status === 'rejected');
  if (rejected.length > 0) {
    throw new Error(
      `${rejected.length}/${sessions} HLS session(s) failed: ` +
        rejected
          .map((result) => result.reason?.message ?? String(result.reason))
          .join('; '),
    );
  }

  const busy = fulfilled.reduce((sum, result) => sum + result.value.busyRetries, 0);
  const segments = fulfilled.reduce(
    (sum, result) => sum + result.value.fetchedSegments,
    0,
  );
  if (busy > 0) {
    notes.push(`HLS start returned 503 Busy ${busy} time(s) before a slot freed`);
  }
  notes.push(`${segments} HLS segment(s) fetched across ${sessions} session(s)`);

  log.debug(`hls finished with ${sessions} session(s), ${segments} segments`);
  return { sessions, notes };
}

/**
 * One point-in-time HLS seek: start at `startSeconds`, wait for the master,
 * fetch the first available segment, then release the session. Used by the
 * seek-storm scenario to exercise the transcode seek/cancel path.
 *
 * Metrics use the caller's scenario name with an `hls.` op prefix so seek
 * runs remain distinguishable from steady-state HLS playback.
 */
export async function seekOnce(ctx, { item, startSeconds, clientSessionId, endAt, scenario }) {
  const { client, metrics, config } = ctx;
  const prefix = 'hls';
  const startDeadline = Math.min(
    endAt,
    performance.now() + startWindowMs(config),
  );

  let session = null;
  let busyRetries = 0;
  while (!session && hasTimeLeft(startDeadline)) {
    const result = await startSession(client, metrics, {
      scenario,
      prefix,
      item,
      clientSessionId,
      startSeconds,
    });
    if (!result.busy) {
      session = result;
    } else {
      busyRetries += 1;
      await sleep(config.stream.hls.busyRetryMs);
    }
  }
  if (!session) {
    throw new TargetError(
      'HLS seek session did not start (transcode slot stayed busy)',
    );
  }

  try {
    const master = await waitForMaster(client, metrics, {
      scenario,
      prefix,
      masterUrl: session.masterUrl,
      endAt,
      config,
    });
    if (!master) return { busyRetries, fetchedSegments: 0 };

    const variants = playlistChildren(
      playlistUris(master, session.masterUrl),
    );
    if (variants.length === 0) return { busyRetries, fetchedSegments: 0 };
    const variantUrl =
      variants[
        Math.min(
          Math.max(0, config.stream.hls.variantIndex),
          variants.length - 1,
        )
      ];

    let segments = [];
    const segmentDeadline = Math.min(
      endAt,
      performance.now() + startWindowMs(config),
    );
    while (segments.length === 0 && hasTimeLeft(segmentDeadline)) {
      const playlist = await client.request({ url: variantUrl });
      metrics.observe({
        scenario,
        op: opName(prefix, 'playlist'),
        result: playlist,
        expectedStatuses: [200, 404],
      });
      if (playlist.status === 200 && typeof playlist.text === 'string') {
        segments = segmentChildren(playlistUris(playlist.text, variantUrl));
      }
      if (segments.length === 0) {
        await sleep(config.stream.hls.playlistPollMs);
      }
    }
    if (segments.length === 0) return { busyRetries, fetchedSegments: 0 };

    const segmentUrl = segments[segments.length - 1];
    const segment = await client.request({
      url: segmentUrl,
      maxBodyBytes: config.timeouts.maxBodyBytes,
    });
    metrics.observe({
      scenario,
      op: opName(prefix, 'segment'),
      result: segment,
      expectedStatuses: [200],
    });
    return { busyRetries, fetchedSegments: 1 };
  } finally {
    await endSession(client, metrics, {
      scenario,
      prefix,
      sessionId: session.sessionId,
    });
  }
}
