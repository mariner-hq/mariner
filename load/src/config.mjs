/**
 * Config loading, merging, validation and redaction.
 *
 * Precedence: CLI flags > environment > config file > built-in defaults.
 * Credentials can therefore live in env vars instead of a file. The config
 * hash recorded in the summary is over the raw file bytes; the summary never
 * contains the password.
 */

import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';

export const DEFAULTS = Object.freeze({
  baseUrl: 'http://127.0.0.1:7797',
  credentials: { username: '', password: '' },
  safety: {
    allowRemote: false,
    allowWriteScenarios: false,
    insecureTls: false,
  },
  discovery: {
    pageSize: 100,
    maxLibraries: 20,
    maxItemsPerLibrary: 300,
    probeItems: 40,
    minHlsHeight: 480,
    libraryTypes: ['movie', 'tv', 'music'],
    explicitOnly: false,
  },
  items: { direct: [], remux: [], hls: [], detail: [] },
  stream: {
    rangeBytes: 262_144,
    remux: { anchorStepSeconds: 30 },
    hls: {
      variantIndex: 0,
      segmentRequestsPerPoll: 3,
      playlistPollMs: 1_000,
      masterTimeoutMs: 30_000,
      busyRetryMs: 2_000,
    },
  },
  browse: {
    limit: 50,
    sorts: ['added_desc'],
    thinkTimeMs: 10,
  },
  search: {
    terms: ['the'],
    limit: 25,
    thinkTimeMs: 10,
  },
  sessionCaps: {
    hlsMaxConcurrent: null,
    hlsMaxPerUser: null,
    remuxMaxConcurrent: null,
  },
  timeouts: {
    requestMs: 60_000,
    maxBodyBytes: 8 * 1024 * 1024,
  },
  stats: { maxSamplesPerOp: 50_000 },
  output: {
    dir: 'load/results',
    formats: ['json', 'csv'],
  },
  thresholds: {
    enabled: true,
    minRequests: 50,
    p50Ms: 500,
    p95Ms: 2_000,
    p99Ms: 5_000,
    errorRate: 0.01,
  },
  scenarios: {
    direct: {
      sessions: 4,
      durationSeconds: 60,
      rangeBytes: null,
      thinkTimeMs: 10,
    },
    remux: {
      sessions: 1,
      durationSeconds: 60,
      rangeBytes: 262_144,
      thinkTimeMs: 50,
    },
    hls: {
      sessions: 1,
      durationSeconds: 60,
      startSeconds: 0,
    },
    seek: {
      workers: 8,
      durationSeconds: 45,
      rangeBytes: 131_072,
      thinkTimeMs: 0,
      hlsSeeks: 2,
      hlsSeeksEnabled: true,
      hlsSeekGapMs: 250,
    },
    browse: { workers: 4, durationSeconds: 60 },
    search: { workers: 2, durationSeconds: 45 },
    jobs: {
      requests: 20,
      concurrency: 2,
      tier: null,
      videoCodec: null,
      drainTimeoutSeconds: 120,
      pollIntervalMs: 1_000,
      cleanup: false,
    },
    mixed: {
      durationSeconds: 120,
      directSessions: 4,
      remuxSessions: 1,
      hlsSessions: 1,
      seekWorkers: 2,
      browseWorkers: 4,
      searchWorkers: 1,
      jobRequests: 0,
    },
  },
});

const ENV = {
  baseUrl: 'MARINER_LOAD_BASE_URL',
  username: 'MARINER_LOAD_USERNAME',
  password: 'MARINER_LOAD_PASSWORD',
  config: 'MARINER_LOAD_CONFIG',
};

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

export function deepMerge(base, override) {
  if (!isPlainObject(base) || !isPlainObject(override)) {
    return override === undefined ? base : override;
  }
  const result = { ...base };
  for (const [key, value] of Object.entries(override)) {
    if (value === undefined) continue;
    result[key] =
      isPlainObject(value) && isPlainObject(base[key])
        ? deepMerge(base[key], value)
        : value;
  }
  return result;
}

function parseConfigFile(filePath) {
  const absolute = path.resolve(filePath);
  const raw = fs.readFileSync(absolute, 'utf8');
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    throw new Error(`config ${absolute} is not valid JSON: ${error.message}`);
  }
  if (!isPlainObject(parsed)) {
    throw new Error(`config ${absolute} must contain a JSON object`);
  }
  return {
    absolute,
    parsed,
    sha256: crypto.createHash('sha256').update(raw).digest('hex'),
  };
}

/**
 * @param {{ argv: Record<string, unknown>, env?: NodeJS.ProcessEnv }} input
 */
export function loadConfig({ argv, env = process.env }) {
  const configPath = argv.config ?? env[ENV.config];
  let file = null;
  let config = DEFAULTS;

  if (configPath) {
    file = parseConfigFile(configPath);
    config = deepMerge(DEFAULTS, file.parsed);
  }

  const envOverrides = {};
  if (env[ENV.baseUrl]) envOverrides.baseUrl = env[ENV.baseUrl];
  if (env[ENV.username] || env[ENV.password]) {
    envOverrides.credentials = {
      username: env[ENV.username] ?? config.credentials.username,
      password: env[ENV.password] ?? config.credentials.password,
    };
  }
  config = deepMerge(config, envOverrides);

  const cliOverrides = {};
  if (argv.baseUrl !== undefined) cliOverrides.baseUrl = argv.baseUrl;
  if (argv.username !== undefined || argv.password !== undefined) {
    cliOverrides.credentials = {
      username: argv.username ?? config.credentials.username,
      password: argv.password ?? config.credentials.password,
    };
  }

  if (argv.allowRemote === true) {
    cliOverrides.safety = { allowRemote: true };
  }
  if (argv.allowWrites === true) {
    cliOverrides.safety = {
      ...(cliOverrides.safety ?? {}),
      allowWriteScenarios: true,
    };
  }
  if (argv.insecureTls === true) {
    cliOverrides.safety = {
      ...(cliOverrides.safety ?? {}),
      insecureTls: true,
    };
  }
  if (argv.out !== undefined) cliOverrides.output = { dir: argv.out };
  if (argv.noThresholds === true) cliOverrides.thresholds = { enabled: false };
  config = deepMerge(config, cliOverrides);

  const warnings = [];
  if (file) {
    for (const key of Object.keys(file.parsed)) {
      if (!(key in DEFAULTS)) {
        warnings.push(`unknown top-level config key "${key}" (ignored)`);
      }
    }
  }
  if (!file && !configPath) {
    warnings.push(
      'no config file supplied — using defaults + env (see load/config.example.json)',
    );
  }

  return {
    config,
    source: {
      path: file?.absolute ?? null,
      sha256: file?.sha256 ?? null,
    },
    warnings,
  };
}

/** @param {ReturnType<typeof loadConfig>['config']} config */
export function validateConfig(config) {
  const errors = [];

  let parsed = null;
  try {
    parsed = new URL(config.baseUrl);
  } catch {
    errors.push(`baseUrl is not a valid URL: ${config.baseUrl}`);
  }
  if (parsed && parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    errors.push('baseUrl must use http or https');
  }
  if (parsed && parsed.pathname !== '/' && parsed.pathname !== '') {
    errors.push('baseUrl must be an origin only (no path component)');
  }

  const positive = (value, label, integer = false) => {
    if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) {
      errors.push(`${label} must be a positive number`);
    } else if (integer && !Number.isInteger(value)) {
      errors.push(`${label} must be an integer`);
    }
  };

  positive(config.timeouts.requestMs, 'timeouts.requestMs', true);
  positive(config.timeouts.maxBodyBytes, 'timeouts.maxBodyBytes', true);
  positive(config.stats.maxSamplesPerOp, 'stats.maxSamplesPerOp', true);
  positive(config.discovery.pageSize, 'discovery.pageSize', true);
  positive(config.discovery.maxLibraries, 'discovery.maxLibraries', true);
  positive(config.discovery.maxItemsPerLibrary, 'discovery.maxItemsPerLibrary', true);
  positive(config.discovery.probeItems, 'discovery.probeItems', true);
  positive(config.discovery.minHlsHeight, 'discovery.minHlsHeight', true);
  positive(config.stream.rangeBytes, 'stream.rangeBytes', true);
  positive(config.stream.hls.segmentRequestsPerPoll, 'stream.hls.segmentRequestsPerPoll', true);
  positive(config.stream.hls.playlistPollMs, 'stream.hls.playlistPollMs', true);
  positive(config.stream.hls.masterTimeoutMs, 'stream.hls.masterTimeoutMs', true);
  positive(config.stream.hls.busyRetryMs, 'stream.hls.busyRetryMs', true);
  positive(config.browse.limit, 'browse.limit', true);
  positive(config.search.limit, 'search.limit', true);
  if (!Array.isArray(config.browse.sorts) || config.browse.sorts.length === 0) {
    errors.push('browse.sorts must be a non-empty array');
  }
  if (!Array.isArray(config.search.terms) || config.search.terms.length === 0) {
    errors.push('search.terms must be a non-empty array');
  }
  if (!Array.isArray(config.output.formats) || config.output.formats.length === 0) {
    errors.push('output.formats must be a non-empty array');
  }
  for (const format of config.output.formats) {
    if (format !== 'json' && format !== 'csv') {
      errors.push(`unsupported output format "${format}" (use json or csv)`);
    }
  }

  for (const [name, scenario] of Object.entries(config.scenarios)) {
    if (!isPlainObject(scenario)) {
      errors.push(`scenarios.${name} must be an object`);
      continue;
    }
    if (scenario.durationSeconds !== undefined) {
      positive(scenario.durationSeconds, `scenarios.${name}.durationSeconds`);
    }
  }

  if (errors.length > 0) {
    throw new Error(`invalid config:\n- ${errors.join('\n- ')}`);
  }
}

/** A copy safe to print/log — never exposes the password. */
export function redactConfig(config) {
  return {
    ...structuredClone(config),
    credentials: {
      username: config.credentials.username,
      password: config.credentials.password ? '<redacted>' : '',
    },
  };
}
