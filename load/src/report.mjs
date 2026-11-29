/** Summary assembly, threshold evaluation, artifacts and console output. */

import fs from 'node:fs';
import path from 'node:path';

function pct(value) {
  return `${(value * 100).toFixed(2)}%`;
}

function ms(value) {
  if (value === null || value === undefined) return 'n/a';
  if (value < 10) return `${value.toFixed(2)}ms`;
  return `${value.toFixed(1)}ms`;
}

export function evaluateThresholds(totals, thresholds) {
  if (!thresholds || thresholds.enabled === false) {
    return { enabled: false, passed: true, checks: [] };
  }

  const checks = [];
  const add = (name, actual, limit, pass, detail) =>
    checks.push({ name, actual, limit, pass, detail: detail ?? null });

  add(
    'minRequests',
    totals.requests,
    thresholds.minRequests,
    totals.requests >= thresholds.minRequests,
  );

  for (const [key, limitKey] of [
    ['p50', 'p50Ms'],
    ['p95', 'p95Ms'],
    ['p99', 'p99Ms'],
  ]) {
    const actual = totals.latency[key];
    const limit = thresholds[limitKey];
    add(
      `${key}Ms`,
      actual,
      limit,
      actual !== null && actual <= limit,
      actual === null ? 'no latency samples recorded' : null,
    );
  }

  add(
    'errorRate',
    totals.errorRate,
    thresholds.errorRate,
    totals.errorRate <= thresholds.errorRate,
  );

  return {
    enabled: true,
    passed: checks.every((check) => check.pass),
    checks,
  };
}

export function buildSummary({
  run,
  metrics,
  thresholds,
  notes = [],
  gaps = [],
  failures = [],
}) {
  const snapshot = metrics.snapshot();
  const evaluated = evaluateThresholds(snapshot.totals, thresholds);
  return {
    schemaVersion: 1,
    run,
    passed: evaluated.passed && failures.length === 0,
    thresholds: { limits: thresholds, ...evaluated },
    totals: snapshot.totals,
    scenarios: snapshot.scenarios,
    ops: snapshot.ops,
    notes,
    gaps,
    failures,
  };
}

function escapeCsv(value) {
  const text = String(value ?? '');
  if (/[",\n]/.test(text)) return `"${text.replaceAll('"', '""')}"`;
  return text;
}

function csvNumber(value) {
  return value === null || value === undefined ? '' : String(value);
}

export function toCsv(summary) {
  const header = [
    'scenario',
    'op',
    'requests',
    'ok',
    'expected',
    'errors',
    'errorRate',
    'saturated',
    'p50Ms',
    'p95Ms',
    'p99Ms',
    'meanMs',
    'maxMs',
    'totalP50Ms',
    'totalP95Ms',
    'totalP99Ms',
    'bytes',
  ];
  const rows = summary.ops.map((op) => [
    op.scenario,
    op.op,
    op.requests,
    op.ok,
    op.expected,
    op.errors,
    op.errorRate.toFixed(6),
    op.saturated,
    csvNumber(op.latency.p50),
    csvNumber(op.latency.p95),
    csvNumber(op.latency.p99),
    csvNumber(op.latency.mean),
    csvNumber(op.latency.max),
    csvNumber(op.total.p50),
    csvNumber(op.total.p95),
    csvNumber(op.total.p99),
    op.bytes,
  ]);
  return [header, ...rows]
    .map((row) => row.map(escapeCsv).join(','))
    .join('\n') + '\n';
}

export function writeArtifacts(summary, { dir, formats }) {
  const absoluteDir = path.resolve(dir);
  fs.mkdirSync(absoluteDir, { recursive: true });
  const written = { json: null, csv: null };

  if (formats.includes('json')) {
    const file = path.join(absoluteDir, `${summary.run.id}.json`);
    fs.writeFileSync(file, `${JSON.stringify(summary, null, 2)}\n`);
    written.json = file;
  }
  if (formats.includes('csv')) {
    const file = path.join(absoluteDir, `${summary.run.id}.csv`);
    fs.writeFileSync(file, toCsv(summary));
    written.csv = file;
  }
  return written;
}

function pad(value, width) {
  return String(value).padEnd(width);
}

function padStart(value, width) {
  return String(value).padStart(width);
}

export function printSummary(summary, { artifacts } = {}) {
  const { run, totals, ops, notes, gaps, failures } = summary;

  console.log('');
  console.log(`Mariner load harness — ${run.scenario}`);
  console.log(`  target      ${run.baseUrl}`);
  console.log(`  started     ${run.startedAt}`);
  console.log(`  duration    ${run.durationSeconds.toFixed(1)}s`);
  console.log(`  seed        ${run.seed}`);
  console.log(`  command     ${run.command}`);
  console.log(
    `  items       direct=${run.items.direct} remux=${run.items.remux} ` +
      `hls=${run.items.hls} detail=${run.items.detail}`,
  );
  console.log(
    `  caps        hls=${run.caps.hlsMaxConcurrent}/${run.caps.hlsMaxPerUser} ` +
      `remux=${run.caps.remuxMaxConcurrent} (${run.caps.source})`,
  );
  console.log('');

  if (ops.length === 0) {
    console.log('  (no requests recorded)');
  } else {
    const nameWidth = Math.max(
      18,
      ...ops.map((op) => `${op.scenario}/${op.op}`.length),
    );
    console.log(
      `  ${pad('op', nameWidth)} ${padStart('reqs', 8)} ${padStart('err', 6)} ` +
        `${padStart('err%', 7)} ${padStart('p50', 9)} ${padStart('p95', 9)} ` +
        `${padStart('p99', 9)} ${padStart('req/s', 8)}`,
    );
    for (const op of ops) {
      console.log(
        `  ${pad(`${op.scenario}/${op.op}`, nameWidth)} ${padStart(op.requests, 8)} ` +
          `${padStart(op.errors, 6)} ${padStart(pct(op.errorRate), 7)} ` +
          `${padStart(ms(op.latency.p50), 9)} ${padStart(ms(op.latency.p95), 9)} ` +
          `${padStart(ms(op.latency.p99), 9)} ` +
          `${padStart((op.requests / Math.max(0.001, run.durationSeconds)).toFixed(1), 8)}`,
      );
    }
    console.log('  ' + '-'.repeat(nameWidth + 62));
    console.log(
      `  ${pad('TOTAL', nameWidth)} ${padStart(totals.requests, 8)} ` +
        `${padStart(totals.errors, 6)} ${padStart(pct(totals.errorRate), 7)} ` +
        `${padStart(ms(totals.latency.p50), 9)} ${padStart(ms(totals.latency.p95), 9)} ` +
        `${padStart(ms(totals.latency.p99), 9)} ` +
        `${padStart((totals.requests / Math.max(0.001, run.durationSeconds)).toFixed(1), 8)}`,
    );
  }

  if (summary.thresholds.enabled) {
    console.log('');
    for (const check of summary.thresholds.checks) {
      const actual =
        check.name === 'errorRate'
          ? pct(check.actual)
          : check.name === 'minRequests'
            ? String(check.actual)
            : ms(check.actual);
      const limit =
        check.name === 'errorRate'
          ? pct(check.limit)
          : check.name === 'minRequests'
            ? String(check.limit)
            : ms(check.limit);
      console.log(
        `  ${check.pass ? 'PASS' : 'FAIL'} ${pad(check.name, 13)} ` +
          `${actual} (limit ${limit})${check.detail ? ` — ${check.detail}` : ''}`,
      );
    }
  }

  if (notes.length > 0) {
    console.log('');
    for (const note of notes) console.log(`  note  ${note}`);
  }
  if (gaps.length > 0) {
    console.log('');
    for (const gap of gaps) console.log(`  gap   ${gap}`);
  }
  if (failures.length > 0) {
    console.log('');
    for (const failure of failures) console.log(`  FAIL  ${failure}`);
  }

  console.log('');
  console.log(`  result  ${summary.passed ? 'PASS' : 'FAIL'}`);
  if (artifacts?.json) console.log(`  json    ${artifacts.json}`);
  if (artifacts?.csv) console.log(`  csv     ${artifacts.csv}`);
  console.log('');
}
