import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { DEFAULTS } from '../src/config.mjs';
import { HttpClient } from '../src/http-client.mjs';
import { login, resolveSessionCaps } from '../src/auth.mjs';
import { discover } from '../src/discover.mjs';
import { Metrics } from '../src/metrics.mjs';
import { createRandom } from '../src/random.mjs';
import { createLogger } from '../src/log.mjs';
import { evaluateThresholds } from '../src/report.mjs';
import { main } from '../src/cli.mjs';
import * as directScenario from '../src/scenarios/direct.mjs';
import * as remuxScenario from '../src/scenarios/remux.mjs';
import * as hlsScenario from '../src/scenarios/hls.mjs';

const TOKEN = 'load-test-token';
const SESSION_ID = '11111111-2222-4333-8444-555555555555';

function json(response, status, body) {
  const payload = Buffer.from(JSON.stringify(body));
  response.writeHead(status, {
    'content-type': 'application/json',
    'content-length': payload.length,
  });
  response.end(payload);
}

function text(response, status, body, type = 'application/vnd.apple.mpegurl') {
  const payload = Buffer.from(body);
  response.writeHead(status, {
    'content-type': type,
    'content-length': payload.length,
  });
  response.end(payload);
}

function readBody(request) {
  return new Promise((resolve) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
  });
}

function createMockMariner() {
  return http.createServer(async (request, response) => {
    const url = new URL(request.url, `http://${request.headers.host}`);
    const path = url.pathname;

    if (request.method === 'POST' && path === '/api/v1/auth/login') {
      const body = JSON.parse((await readBody(request)) || '{}');
      if (body.username !== 'load' || body.password !== 'secret') {
        return json(response, 401, { code: 'unauthorized', message: 'bad credentials' });
      }
      return json(response, 200, {
        token: TOKEN,
        user: { id: 'user-1', username: 'load', is_admin: true },
      });
    }

    if (path === '/api/v1/settings') {
      return json(response, 200, {
        editable: [
          { key: 'hls.max_concurrent_sessions', value: 1 },
          { key: 'hls.max_sessions_per_user', value: 1 },
          { key: 'remux.max_concurrent', value: 2 },
        ],
        read_only: [],
      });
    }

    if (path === '/api/v1/libraries') {
      return json(response, 200, [
        { id: 'lib-1', name: 'Movies', type: 'movie', item_count: 2 },
      ]);
    }

    if (path === '/api/v1/libraries/lib-1/items') {
      return json(response, 200, {
        items: [
          {
            kind: 'movie',
            item: {
              id: 'item-mp4',
              library_id: 'lib-1',
              path: '/media/movies/one.mp4',
              size: 1000,
              title: 'One',
              album_id: null,
            },
          },
          {
            kind: 'movie',
            item: {
              id: 'item-mkv',
              library_id: 'lib-1',
              path: '/media/movies/two.mkv',
              size: 2000,
              title: 'Two',
              album_id: null,
            },
          },
        ],
        total: 2,
        offset: 0,
        limit: 100,
      });
    }

    const tech = path.match(/^\/api\/v1\/items\/([^/]+)\/technical-info$/);
    if (tech) {
      const summary =
        tech[1] === 'item-mkv'
          ? {
              container: 'matroska,webm',
              video_codec: 'h264',
              audio_codec: 'aac',
              resolution_height: 1080,
              duration_seconds: 120,
            }
          : {
              container: 'mov,mp4,m4a,3gp,3g2,mj2',
              video_codec: 'h264',
              audio_codec: 'aac',
              resolution_height: 720,
              duration_seconds: 120,
            };
      return json(response, 200, {
        summary,
        audio_tracks: [],
        subtitle_tracks: [],
      });
    }

    if (path.startsWith('/api/v1/items/') && path.endsWith('/stream')) {
      if (request.method === 'HEAD') {
        response.writeHead(200, { 'content-type': 'video/mp4' });
        return response.end();
      }
      const range = request.headers.range;
      const itemId = path.split('/')[4];
      const size = itemId === 'item-mkv' ? 2000 : 1000;
      const match = range && /^bytes=(\d+)-(\d+)$/.exec(range);
      if (!match) {
        const payload = Buffer.alloc(size, 1);
        response.writeHead(200, {
          'content-type': 'video/mp4',
          'content-length': payload.length,
        });
        return response.end(payload);
      }
      const start = Math.min(Number(match[1]), size - 1);
      const end = Math.min(Number(match[2]), size - 1);
      const payload = Buffer.alloc(Math.max(0, end - start + 1), 1);
      response.writeHead(206, {
        'content-type': 'video/mp4',
        'content-range': `bytes ${start}-${end}/${size}`,
        'content-length': payload.length,
      });
      return response.end(payload);
    }

    if (path.startsWith('/api/v1/items/') && path.endsWith('/hls')) {
      return json(response, 200, {
        session_id: SESSION_ID,
        master_playlist_url: `/api/v1/hls/${SESSION_ID}/master.m3u8`,
        active_tiers: ['720p'],
        duration_seconds: 120,
        start_seconds: 0,
      });
    }

    if (request.method === 'DELETE' && path === `/api/v1/hls/${SESSION_ID}`) {
      response.writeHead(204);
      return response.end();
    }

    if (path === `/api/v1/hls/${SESSION_ID}/master.m3u8`) {
      return text(
        response,
        200,
        '#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\n720p/playlist.m3u8\n',
      );
    }

    if (path === `/api/v1/hls/${SESSION_ID}/720p/playlist.m3u8`) {
      return text(
        response,
        200,
        '#EXTM3U\n#EXTINF:6,\nsegment_000.ts\n',
      );
    }

    if (path === '/api/v1/hls/' + SESSION_ID + '/720p/segment_000.ts') {
      response.writeHead(200, {
        'content-type': 'video/mp2t',
        'content-length': 64,
      });
      return response.end(Buffer.alloc(64, 2));
    }

    if (path === '/api/v1/home') {
      return json(response, 200, {
        libraries: [],
        featured: [],
        continue_watching: [],
        up_next: [],
        favorites: [],
        recently_added: [],
      });
    }
    if (path === '/api/v1/browse' || path === '/api/v1/browse/favorites') {
      return json(response, 200, { items: [], total: 0, offset: 0, limit: 50 });
    }
    if (path === '/api/v1/continue-watching' || path === '/api/v1/genres') {
      return json(response, 200, []);
    }
    if (path === '/api/v1/people') {
      return json(response, 200, { items: [], total: 0, offset: 0, limit: 50 });
    }
    if (path === '/api/v1/search') {
      return json(response, 200, {
        items: [],
        people: [],
        total: 0,
        offset: 0,
        limit: 25,
      });
    }

    const detail = path.match(/^\/api\/v1\/items\/([^/]+)$/);
    if (detail) {
      const id = detail[1];
      return json(response, 200, {
        id,
        library_id: 'lib-1',
        path: id === 'item-mkv' ? '/media/movies/two.mkv' : '/media/movies/one.mp4',
        size: id === 'item-mkv' ? 2000 : 1000,
        title: id,
        album_id: null,
      });
    }

    return json(response, 404, { code: 'not_found', message: `no mock for ${path}` });
  });
}

async function withHarness(callback) {
  const server = createMockMariner();
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();

  const config = structuredClone(DEFAULTS);
  config.baseUrl = `http://127.0.0.1:${port}`;
  config.credentials = { username: 'load', password: 'secret' };
  config.discovery.maxItemsPerLibrary = 10;
  config.discovery.probeItems = 10;
  config.stream.rangeBytes = 128;
  config.stream.hls.playlistPollMs = 50;
  config.stream.hls.masterTimeoutMs = 2000;
  config.stream.hls.busyRetryMs = 50;

  const client = new HttpClient(config.baseUrl, { maxSockets: 16 });
  try {
    await callback({ client, config, server });
  } finally {
    client.close();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

test('discovery classifies direct, remux and HLS targets', async () => {
  await withHarness(async ({ client, config }) => {
    const auth = await login(client, config.credentials);
    client.setDefaultHeader('cookie', auth.cookie);
    const caps = await resolveSessionCaps({ client, isAdmin: true, config });
    assert.equal(caps.hlsMaxConcurrent, 1);
    assert.equal(caps.remuxMaxConcurrent, 2);
    assert.equal(caps.source, 'server:/api/v1/settings');

    const discovery = await discover({ client, config, log: createLogger() });
    assert.equal(discovery.counts.all, 2);
    assert.equal(discovery.items.direct.length, 2);
    assert.equal(discovery.items.remux.length, 1);
    assert.equal(discovery.items.remux[0].id, 'item-mkv');
    assert.equal(discovery.items.hls.length, 2);
    assert.equal(discovery.items.download.length, 2);
  });
});

test('CLI discover command passes preflight and exits 0', async () => {
  await withHarness(async ({ config }) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mariner-load-'));
    const configPath = path.join(dir, 'config.json');
    fs.writeFileSync(
      configPath,
      JSON.stringify({
        baseUrl: config.baseUrl,
        credentials: config.credentials,
        output: { dir: path.join(dir, 'results') },
        scenarios: { mixed: { durationSeconds: 1 } },
      }),
    );
    try {
      const code = await main(['discover', '--config', configPath]);
      assert.equal(code, 0);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

test('CLI mixed run writes a JSON summary', async () => {
  await withHarness(async ({ config }) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mariner-load-'));
    const out = path.join(dir, 'results');
    const configPath = path.join(dir, 'config.json');
    fs.writeFileSync(
      configPath,
      JSON.stringify({
        baseUrl: config.baseUrl,
        credentials: config.credentials,
        output: { dir: out },
        stream: {
          hls: { playlistPollMs: 50, masterTimeoutMs: 2000, busyRetryMs: 50 },
        },
        scenarios: { mixed: { durationSeconds: 0.5 } },
      }),
    );
    try {
      const code = await main([
        'mixed',
        '--config',
        configPath,
        '--duration',
        '0.5',
        '--no-thresholds',
      ]);
      assert.equal(code, 0);
      const files = fs.readdirSync(out).filter((file) => file.endsWith('.json'));
      assert.equal(files.length, 1);
      const summary = JSON.parse(
        fs.readFileSync(path.join(out, files[0]), 'utf8'),
      );
      assert.equal(summary.run.scenario, 'mixed');
      assert.equal(summary.passed, true);
      assert.ok(summary.ops.length > 0);
      assert.ok(summary.totals.requests > 0);
      assert.equal(summary.run.items.direct, 2);

      const csvFile = files[0].replace(/\.json$/, '.csv');
      const csv = fs.readFileSync(path.join(out, csvFile), 'utf8');
      assert.match(csv.split('\n')[0], /^scenario,op,requests,/);
      assert.ok(csv.trim().split('\n').length > 1);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

test('direct, remux and HLS scenarios record successful requests', async () => {
  await withHarness(async ({ client, config }) => {
    const auth = await login(client, config.credentials);
    client.setDefaultHeader('cookie', auth.cookie);
    const caps = await resolveSessionCaps({ client, isAdmin: true, config });
    const discovery = await discover({ client, config, log: createLogger() });
    const metrics = new Metrics({ maxSamplesPerOp: 1000 });

    const ctx = {
      client,
      config,
      caps,
      auth,
      items: discovery.items,
      libraries: discovery.libraries,
      metrics,
      random: createRandom(42),
      runId: 'load-test',
      log: createLogger(),
      baseUrl: config.baseUrl,
    };

    const direct = await directScenario.run(ctx, {
      sessions: 2,
      durationSeconds: 0.3,
      endAt: performance.now() + 300,
      rangeBytes: 128,
      thinkTimeMs: 0,
    });
    assert.equal(direct.sessions, 2);

    const remux = await remuxScenario.run(ctx, {
      sessions: 2,
      durationSeconds: 0.3,
      endAt: performance.now() + 300,
      rangeBytes: 128,
      thinkTimeMs: 0,
    });
    assert.equal(remux.sessions, 2); // clamped to remux.max_concurrent=2

    const hls = await hlsScenario.run(ctx, {
      sessions: 1,
      durationSeconds: 0.4,
      endAt: performance.now() + 400,
    });
    assert.equal(hls.sessions, 1);

    const snapshot = metrics.snapshot();
    const opNames = snapshot.ops.map((op) => op.op);
    for (const expected of [
      'direct.range',
      'remux.head',
      'remux.range',
      'start',
      'master',
      'playlist',
      'segment',
      'stop',
    ]) {
      assert.ok(opNames.includes(expected), `missing op ${expected}`);
    }
    assert.equal(snapshot.totals.errors, 0);
    assert.ok(snapshot.totals.requests > 0);

    const thresholds = {
      enabled: true,
      minRequests: 1,
      p50Ms: 10_000,
      p95Ms: 10_000,
      p99Ms: 10_000,
      errorRate: 0.01,
    };
    assert.equal(evaluateThresholds(snapshot.totals, thresholds).passed, true);
  });
});
