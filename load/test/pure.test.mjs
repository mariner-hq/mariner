import test from 'node:test';
import assert from 'node:assert/strict';

import { percentile, summarizeSamples, Metrics } from '../src/metrics.mjs';
import { remuxProfileFor, remuxablePair } from '../src/remux.mjs';
import {
  playlistUris,
  playlistChildren,
  segmentChildren,
} from '../src/hls-playlist.mjs';
import { deepMerge, DEFAULTS, redactConfig } from '../src/config.mjs';
import { parseArgs } from '../src/cli.mjs';
import { formatCommand, shellQuote } from '../src/environment.mjs';

test('percentile interpolates and handles empty input', () => {
  assert.equal(percentile([], 0.5), null);
  assert.equal(percentile([10], 0.95), 10);
  assert.equal(percentile([0, 10], 0.5), 5);
  assert.equal(percentile([0, 10, 20], 0.5), 10);
  assert.equal(percentile([0, 10, 20, 30], 0.5), 15);
});

test('Metrics separates expected saturation from errors', () => {
  const metrics = new Metrics({ maxSamplesPerOp: 100 });
  const base = { ttfbMs: 10, totalMs: 12, bytes: 100 };
  metrics.observe({
    scenario: 'hls',
    op: 'start',
    result: { ...base, status: 200 },
    expectedStatuses: [200, 503],
  });
  metrics.observe({
    scenario: 'hls',
    op: 'start',
    result: { ...base, status: 503 },
    expectedStatuses: [200, 503],
  });
  metrics.observe({
    scenario: 'hls',
    op: 'start',
    result: { ...base, status: 500 },
    expectedStatuses: [200, 503],
  });

  const snapshot = metrics.snapshot();
  assert.equal(snapshot.totals.requests, 3);
  assert.equal(snapshot.totals.errors, 1);
  assert.equal(snapshot.totals.saturated, 1);
  assert.equal(snapshot.totals.statuses['503'], 1);
  assert.ok(snapshot.totals.errorRate > 0.3);
});

test('Metrics keeps total percentiles across many samples', () => {
  const metrics = new Metrics({ maxSamplesPerOp: 100 });
  for (let i = 1; i <= 5; i += 1) {
    metrics.observe({
      scenario: 'direct',
      op: 'range',
      result: { status: 206, ttfbMs: i, totalMs: i + 1, bytes: 1 },
      expectedStatuses: [206],
    });
  }
  const snapshot = metrics.snapshot();
  assert.equal(snapshot.totals.latency.p50, 3);
  assert.equal(snapshot.totals.total.p50, 4);
});

test('summarizeSamples reports percentiles', () => {
  const summary = summarizeSamples([1, 2, 3, 4, 5]);
  assert.equal(summary.p50, 3);
  assert.equal(summary.min, 1);
  assert.equal(summary.max, 5);
  assert.equal(summary.mean, 3);
});

test('remux classification mirrors the server whitelist', () => {
  assert.deepEqual(
    remuxProfileFor({ container: 'matroska,webm', video_codec: 'h264', audio_codec: 'aac' }),
    { container: 'mp4', videoCodec: 'h264', audioCodec: 'aac' },
  );
  assert.deepEqual(
    remuxProfileFor({ container: 'matroska', video_codec: 'hevc', audio_codec: 'aac' }),
    { container: 'mp4', videoCodec: 'hevc', audioCodec: 'aac' },
  );
  assert.deepEqual(
    remuxProfileFor({ container: 'matroska', video_codec: 'vp9', audio_codec: 'opus' }),
    { container: 'mp4', videoCodec: 'vp9', audioCodec: 'opus' },
  );
  assert.equal(
    remuxProfileFor({ container: 'mov,mp4,m4a,3gp,3g2,mj2', video_codec: 'h264', audio_codec: 'aac' }),
    null,
  );
  assert.equal(
    remuxProfileFor({ container: 'matroska', video_codec: 'h264', audio_codec: 'ac3' }),
    null,
  );
  assert.equal(
    remuxProfileFor({ container: 'matroska', video_codec: 'mpeg4', audio_codec: 'aac' }),
    null,
  );
  assert.equal(remuxProfileFor(null), null);
  assert.equal(remuxablePair('h264', 'mp3'), true);
  assert.equal(remuxablePair('h264', null), true);
  assert.equal(remuxablePair('vp9', 'aac'), false);
});

test('playlistUris resolves relative hops and filters by kind', () => {
  const master =
    '#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n720p/playlist.m3u8\n/abs/1080p.m3u8\n';
  const urls = playlistUris(master, 'http://localhost:7797/api/v1/hls/s/master.m3u8');
  assert.deepEqual(urls, [
    'http://localhost:7797/api/v1/hls/s/720p/playlist.m3u8',
    'http://localhost:7797/abs/1080p.m3u8',
  ]);
  assert.equal(playlistChildren(urls).length, 2);

  const media = '#EXTM3U\n#EXTINF:6,\nsegment_000.ts\nsegment_001.ts\n';
  const segments = playlistUris(media, 'http://localhost:7797/x/playlist.m3u8');
  assert.deepEqual(segmentChildren(segments), [
    'http://localhost:7797/x/segment_000.ts',
    'http://localhost:7797/x/segment_001.ts',
  ]);
});

test('deepMerge replaces arrays and keeps nested defaults', () => {
  const merged = deepMerge(DEFAULTS, {
    scenarios: { direct: { sessions: 2 } },
    browse: { sorts: ['title_asc'] },
  });
  assert.equal(merged.scenarios.direct.sessions, 2);
  assert.equal(merged.scenarios.direct.durationSeconds, DEFAULTS.scenarios.direct.durationSeconds);
  assert.deepEqual(merged.browse.sorts, ['title_asc']);
  assert.equal(merged.browse.limit, DEFAULTS.browse.limit);
});

test('redactConfig hides the password only', () => {
  const redacted = redactConfig({
    ...structuredClone(DEFAULTS),
    credentials: { username: 'admin', password: 'hunter2' },
  });
  assert.equal(redacted.credentials.username, 'admin');
  assert.equal(redacted.credentials.password, '<redacted>');
});

test('parseArgs handles commands, inline values and help', () => {
  const parsed = parseArgs(['direct', '--sessions=4', '--duration', '2.5', '--seed', '7']);
  assert.equal(parsed.command, 'direct');
  assert.equal(parsed.flags.sessions, 4);
  assert.equal(parsed.flags.duration, 2.5);
  assert.equal(parsed.flags.seed, 7);

  assert.equal(parseArgs(['--help']).flags.help, true);
  assert.equal(parseArgs(['-h']).flags.help, true);
  assert.throws(() => parseArgs(['nope']), /unknown command/);
  assert.throws(() => parseArgs(['direct', '--sessions', '0']), /positive integer/);
});

test('shell quoting keeps commands copy-pasteable', () => {
  assert.equal(shellQuote('load/run.mjs'), 'load/run.mjs');
  assert.equal(shellQuote('a b'), "'a b'");
  assert.equal(formatCommand(['node', 'load/run.mjs', 'direct']), 'node load/run.mjs direct');
});
