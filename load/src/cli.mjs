/** CLI orchestration: parse flags, preflight, run scenarios, emit artifacts. */

import { loadConfig, validateConfig, redactConfig } from './config.mjs';
import { assertSafeTarget } from './targets.mjs';
import { HttpClient } from './http-client.mjs';
import { login, resolveSessionCaps } from './auth.mjs';
import { discover } from './discover.mjs';
import { createLogger } from './log.mjs';
import { createRandom } from './random.mjs';
import { Metrics } from './metrics.mjs';
import { buildSummary, writeArtifacts, printSummary } from './report.mjs';
import { captureEnvironment, formatCommand } from './environment.mjs';
import { API_GAPS } from './gaps.mjs';
import { SetupError, TargetError, PolicyError } from './errors.mjs';
import * as directScenario from './scenarios/direct.mjs';
import * as remuxScenario from './scenarios/remux.mjs';
import * as hlsScenario from './scenarios/hls.mjs';
import * as seekScenario from './scenarios/seek.mjs';
import * as browseScenario from './scenarios/browse.mjs';
import * as searchScenario from './scenarios/search.mjs';
import * as jobsScenario from './scenarios/jobs.mjs';

const SCENARIOS = {
  direct: directScenario,
  remux: remuxScenario,
  hls: hlsScenario,
  seek: seekScenario,
  browse: browseScenario,
  search: searchScenario,
  jobs: jobsScenario,
};

const COMMANDS = new Set(['health', 'discover', 'mixed', ...Object.keys(SCENARIOS)]);

const BOOLEAN_FLAGS = new Set([
  'allow-remote',
  'allow-writes',
  'cleanup',
  'dry-run',
  'help',
  'insecure-tls',
  'no-thresholds',
  'print-config',
  'verbose',
]);

function usage() {
  return `Mariner load harness

Usage:
  node load/run.mjs <command> [options]

Commands:
  health          GET /health and /health/ready (no auth)
  discover        list libraries, targets, tech-info classification, caps
  direct          concurrent direct-play Range reads
  remux           concurrent remux (Direct Stream) sessions
  hls             concurrent HLS transcode sessions
  seek            range seek storm + short HLS seeks
  browse          home/browse/library/detail/favorites listing mix
  search          GET /api/v1/search queries
  jobs            download job-queue burst (writes; needs --allow-writes)
  mixed           all read scenarios concurrently with thresholds

Options:
  --config PATH         JSON config (default: $MARINER_LOAD_CONFIG)
  --base-url URL        override config.baseUrl
  --username NAME       override credentials.username
  --password PASS       override credentials.password
  --duration SECONDS    override the scenario/mixed duration
  --sessions N          override sessions for direct/remux/hls
  --workers N           override workers for seek/browse/search
  --requests N          override the jobs burst request count
  --cleanup             delete downloads created by the jobs scenario
  --seed N              deterministic PRNG seed (default 42)
  --out DIR             artifact directory
  --dry-run             discover targets/caps, then exit without load
  --allow-remote        permit a non-loopback baseUrl (you must own it)
  --allow-writes        permit the jobs scenario (creates real downloads)
  --insecure-tls        disable TLS certificate verification
  --no-thresholds       do not fail on threshold breaches
  --print-config        print the merged config (password redacted) and exit
  --verbose             extra diagnostics on stderr
  -h, --help            this help

Environment:
  MARINER_LOAD_CONFIG, MARINER_LOAD_BASE_URL,
  MARINER_LOAD_USERNAME, MARINER_LOAD_PASSWORD

Safety: never point this harness at an instance you do not own. Load tests
consume CPU, disk I/O, transcode slots, and (with --allow-writes) disk space.`;
}

function parseNumber(value, label, { integer = false, min = 0 } = {}) {
  const n = Number(value);
  if (!Number.isFinite(n) || n <= min || (integer && !Number.isInteger(n))) {
    throw new SetupError(`--${label} needs a ${integer ? 'positive integer' : 'positive number'}`);
  }
  return n;
}

export function parseArgs(argv) {
  const flags = { seed: 42 };
  let command = null;

  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '-h') {
      flags.help = true;
      continue;
    }
    if (!arg.startsWith('--')) {
      if (command) throw new SetupError(`unexpected argument "${arg}"`);
      if (!COMMANDS.has(arg)) {
        throw new SetupError(`unknown command "${arg}" (see --help)`);
      }
      command = arg;
      continue;
    }

    const [name, inline] = arg.slice(2).split('=', 2);
    const take = () => {
      if (inline !== undefined) return inline;
      const next = argv[index + 1];
      if (next === undefined || next.startsWith('--')) {
        throw new SetupError(`--${name} needs a value`);
      }
      index += 1;
      return next;
    };

    switch (name) {
      case 'config':
        flags.config = take();
        break;
      case 'base-url':
        flags.baseUrl = take();
        break;
      case 'username':
        flags.username = take();
        break;
      case 'password':
        flags.password = take();
        break;
      case 'duration':
        flags.duration = parseNumber(take(), name);
        break;
      case 'sessions':
        flags.sessions = parseNumber(take(), name, { integer: true });
        break;
      case 'workers':
        flags.workers = parseNumber(take(), name, { integer: true });
        break;
      case 'requests':
        flags.requests = parseNumber(take(), name, { integer: true });
        break;
      case 'seed':
        flags.seed = parseNumber(take(), name, { integer: true, min: -1 });
        break;
      case 'out':
        flags.out = take();
        break;
      case 'allow-remote':
        flags.allowRemote = true;
        break;
      case 'allow-writes':
        flags.allowWrites = true;
        break;
      case 'insecure-tls':
        flags.insecureTls = true;
        break;
      case 'no-thresholds':
        flags.noThresholds = true;
        break;
      case 'print-config':
        flags.printConfig = true;
        break;
      case 'dry-run':
        flags.dryRun = true;
        break;
      case 'cleanup':
        flags.cleanup = true;
        break;
      case 'verbose':
        flags.verbose = true;
        break;
      case 'help':
      case 'h':
        flags.help = true;
        break;
      default:
        if (!BOOLEAN_FLAGS.has(name)) {
          throw new SetupError(`unknown option "--${name}" (see --help)`);
        }
    }
  }

  return { command, flags };
}

function runIdFor(command, seed) {
  const stamp = new Date().toISOString().replaceAll(':', '-').replaceAll('.', '-');
  return `load-${stamp}-${command}-${seed}`;
}

function itemsSummary(discovery) {
  return {
    direct: discovery.items.direct.length,
    remux: discovery.items.remux.length,
    hls: discovery.items.hls.length,
    detail: discovery.items.detail.length,
    download: discovery.items.download.length,
    all: discovery.counts.all,
    probed: discovery.counts.probed,
  };
}

function printDiscovery(discovery, caps) {
  console.log('Libraries:');
  for (const library of discovery.libraries) {
    console.log(
      `  ${library.id}  ${library.type.padEnd(5)}  ${String(library.items).padStart(7)}  ${library.name}`,
    );
  }
  console.log('');
  console.log('Targets:');
  console.log(`  all=${discovery.counts.all} video=${discovery.counts.video} ` +
    `probed=${discovery.counts.probed}`);
  console.log(`  direct=${discovery.counts.direct} remux=${discovery.counts.remux} ` +
    `hls=${discovery.counts.hls} download=${discovery.counts.download}`);
  console.log('');
  console.log(
    `Caps: hls.max_concurrent_sessions=${caps.hlsMaxConcurrent} ` +
      `hls.max_sessions_per_user=${caps.hlsMaxPerUser} ` +
      `remux.max_concurrent=${caps.remuxMaxConcurrent} (${caps.source})`,
  );

  const sample = (label, list, format) => {
    if (list.length === 0) return;
    console.log('');
    console.log(`${label} (first ${Math.min(5, list.length)}):`);
    for (const item of list.slice(0, 5)) {
      console.log(`  ${item.id}  ${format(item)}`);
    }
  };
  sample('direct', discovery.items.direct, (item) =>
    `${item.size}B ${item.path}`);
  sample('remux', discovery.items.remux, (item) => {
    const profile = item.remuxProfile;
    return `${profile.videoCodec}${profile.audioCodec ? `+${profile.audioCodec}` : ''} ${item.path}`;
  });
  sample('hls', discovery.items.hls, (item) =>
    `${item.tech?.resolution_height ?? '?'}p ${item.path}`);
}

function scenarioOptions(config, command, flags) {
  const options = { ...config.scenarios[command] };
  if (flags.duration !== undefined) options.durationSeconds = flags.duration;
  if (flags.sessions !== undefined && ['direct', 'remux', 'hls'].includes(command)) {
    options.sessions = flags.sessions;
  }
  if (flags.workers !== undefined && ['seek', 'browse', 'search'].includes(command)) {
    options.workers = flags.workers;
  }
  if (command === 'jobs') {
    if (flags.requests !== undefined) options.requests = flags.requests;
    if (flags.cleanup === true) options.cleanup = true;
  }
  return options;
}

async function runMixed(ctx, mixed, notes, failures) {
  const endAt = performance.now() + Math.max(1, mixed.durationSeconds) * 1000;
  const tasks = [];
  const launch = (name, runner, options) => {
    tasks.push({ name, promise: runner.run(ctx, { ...options, endAt }) });
  };

  if (ctx.items.direct.length > 0) {
    launch('direct', directScenario, {
      ...ctx.config.scenarios.direct,
      sessions: mixed.directSessions,
    });
  } else {
    notes.push('mixed: no direct-play items — direct sessions skipped');
  }

  if (ctx.items.remux.length > 0) {
    launch('remux', remuxScenario, {
      ...ctx.config.scenarios.remux,
      sessions: mixed.remuxSessions,
    });
  } else {
    notes.push('mixed: no remuxable item — remux sessions skipped');
  }

  if (ctx.items.hls.length > 0) {
    launch('hls', hlsScenario, {
      ...ctx.config.scenarios.hls,
      sessions: mixed.hlsSessions,
    });
  } else {
    notes.push('mixed: no HLS-eligible item — HLS sessions skipped');
  }

  if (ctx.items.direct.length > 0) {
    launch('seek', seekScenario, {
      ...ctx.config.scenarios.seek,
      workers: mixed.seekWorkers,
      hlsSeeks: mixed.hlsSeeks ?? 0,
    });
  }

  launch('browse', browseScenario, {
    ...ctx.config.scenarios.browse,
    workers: mixed.browseWorkers,
  });
  launch('search', searchScenario, {
    ...ctx.config.scenarios.search,
    workers: mixed.searchWorkers,
  });

  if (mixed.jobRequests > 0) {
    if (!ctx.config.safety.allowWriteScenarios) {
      notes.push('mixed: jobRequests > 0 ignored (requires --allow-writes)');
    } else if (ctx.items.download.length === 0) {
      notes.push('mixed: no probed download item — job burst skipped');
    } else {
      launch('jobs', jobsScenario, {
        ...ctx.config.scenarios.jobs,
        requests: mixed.jobRequests,
        concurrency: mixed.jobsConcurrency ?? 2,
      });
    }
  }

  const settled = await Promise.allSettled(tasks.map((task) => task.promise));
  settled.forEach((result, index) => {
    const name = tasks[index].name;
    if (result.status === 'fulfilled') {
      notes.push(...(result.value.notes ?? []));
    } else {
      failures.push(`${name}: ${result.reason?.message ?? String(result.reason)}`);
    }
  });
}

function describeError(error) {
  if (error instanceof SetupError || error instanceof TargetError || error instanceof PolicyError) {
    return error.message;
  }
  return error?.stack ?? String(error);
}

export async function main(argv) {
  let parsed;
  try {
    parsed = parseArgs(argv);
  } catch (error) {
    process.stderr.write(`[load] error ${error.message}\n`);
    return 2;
  }

  const { command, flags } = parsed;
  if (flags.help) {
    console.log(usage());
    return 0;
  }
  if (!command) {
    if (!flags.printConfig) {
      console.log(usage());
      return 2;
    }
  }

  const log = createLogger({ verbose: flags.verbose });
  let loaded;
  try {
    loaded = loadConfig({ argv: flags });
    validateConfig(loaded.config);
  } catch (error) {
    log.error(error.message);
    return 2;
  }
  const config = loaded.config;

  for (const warning of loaded.warnings) log.warn(warning);

  if (flags.printConfig) {
    console.log(JSON.stringify(redactConfig(config), null, 2));
    return 0;
  }

  try {
    assertSafeTarget(config.baseUrl, config.safety);
  } catch (error) {
    log.error(error.message);
    return 2;
  }

  const runId = runIdFor(command, flags.seed);
  const client = new HttpClient(config.baseUrl, {
    timeoutMs: config.timeouts.requestMs,
    insecureTls: config.safety.insecureTls,
    maxSockets: 256,
    headers: { 'x-mariner-load-run': runId },
  });

  try {
    if (command === 'health') {
      const live = await client.request({ path: '/api/v1/health' });
      const ready = await client.request({ path: '/api/v1/health/ready' });
      console.log(`/api/v1/health        ${live.status || live.error?.code}`);
      console.log(`/api/v1/health/ready  ${ready.status || ready.error?.code}`);
      return live.status === 200 && ready.status === 200 ? 0 : 2;
    }

    let auth;
    let caps;
    let discovery;
    try {
      auth = await login(client, config.credentials);
      client.setDefaultHeader('cookie', auth.cookie);
      log.info(
        `logged in as ${auth.user.username} (${auth.user.isAdmin ? 'admin' : 'standard'})`,
      );
      caps = await resolveSessionCaps({
        client,
        isAdmin: auth.user.isAdmin,
        config,
      });
      log.info(
        `caps: hls=${caps.hlsMaxConcurrent}/${caps.hlsMaxPerUser} ` +
          `remux=${caps.remuxMaxConcurrent} (${caps.source})`,
      );
      discovery = await discover({ client, config, log });
      log.info(
        `discovered ${discovery.counts.all} items ` +
          `(direct=${discovery.counts.direct} remux=${discovery.counts.remux} ` +
          `hls=${discovery.counts.hls})`,
      );
    } catch (error) {
      log.error(describeError(error));
      return 2;
    }

    if (command === 'discover') {
      printDiscovery(discovery, caps);
      return 0;
    }

    if (flags.dryRun) {
      console.log(`target ${config.baseUrl}`);
      printDiscovery(discovery, caps);
      return 0;
    }

    const metrics = new Metrics({
      maxSamplesPerOp: config.stats.maxSamplesPerOp,
    });
    const random = createRandom(flags.seed);
    const ctx = {
      client,
      config,
      caps,
      auth,
      items: discovery.items,
      libraries: discovery.libraries,
      metrics,
      random,
      runId,
      log,
      baseUrl: config.baseUrl,
    };

    const startedAt = new Date();
    const started = performance.now();
    const notes = [...loaded.warnings];
    const failures = [];

    if (command === 'mixed') {
      const mixed = { ...config.scenarios.mixed };
      if (flags.duration !== undefined) mixed.durationSeconds = flags.duration;
      await runMixed(ctx, mixed, notes, failures);
    } else {
      const runner = SCENARIOS[command];
      const options = scenarioOptions(config, command, flags);
      try {
        const result = await runner.run(ctx, options);
        notes.push(...(result.notes ?? []));
      } catch (error) {
        if (
          error instanceof PolicyError ||
          (error instanceof TargetError && metrics.totals.requests === 0)
        ) {
          log.error(error.message);
          return 2;
        }
        failures.push(`${command}: ${error.message}`);
      }
    }

    const elapsedSeconds = Math.max(
      0.001,
      (performance.now() - started) / 1000,
    );
    const summary = buildSummary({
      run: {
        id: runId,
        scenario: command,
        command: formatCommand(process.argv),
        cwd: process.cwd(),
        startedAt: startedAt.toISOString(),
        endedAt: new Date().toISOString(),
        durationSeconds: elapsedSeconds,
        seed: flags.seed,
        baseUrl: config.baseUrl,
        environment: captureEnvironment(),
        configPath: loaded.source.path,
        configSha256: loaded.source.sha256,
        user: auth.user,
        caps,
        items: itemsSummary(discovery),
        libraries: discovery.counts.libraries,
      },
      metrics,
      thresholds: config.thresholds,
      notes,
      gaps: API_GAPS,
      failures,
    });

    let artifacts = {};
    try {
      artifacts = writeArtifacts(summary, config.output);
    } catch (error) {
      log.error(`could not write artifacts: ${error.message}`);
      summary.failures.push(`artifacts: ${error.message}`);
      summary.passed = false;
    }

    printSummary(summary, { artifacts });
    return summary.passed ? 0 : 1;
  } finally {
    client.close();
  }
}
