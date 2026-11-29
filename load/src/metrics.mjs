/**
 * Latency/status aggregation.
 *
 * Every request is fed through `observe()`. Working-set memory stays bounded:
 * each op keeps at most `maxSamplesPerOp` latency samples and, when the cap is
 * hit, deterministically halves the array (keeping every other sample). The
 * true request count is always tracked separately.
 */

/** Linear-interpolated percentile (type 7) over a sorted array. */
export function percentile(sortedValues, q) {
  const n = sortedValues.length;
  if (n === 0) return null;
  if (n === 1) return sortedValues[0];
  const clamped = Math.min(1, Math.max(0, q));
  const index = (n - 1) * clamped;
  const lower = Math.floor(index);
  const upper = Math.ceil(index);
  if (lower === upper) return sortedValues[lower];
  const weight = index - lower;
  return sortedValues[lower] * (1 - weight) + sortedValues[upper] * weight;
}

export function summarizeSamples(samples) {
  if (!samples || samples.length === 0) {
    return { count: 0, min: null, max: null, mean: null, p50: null, p95: null, p99: null };
  }
  const sorted = [...samples].sort((a, b) => a - b);
  let sum = 0;
  for (const value of sorted) sum += value;
  return {
    count: sorted.length,
    min: sorted[0],
    max: sorted[sorted.length - 1],
    mean: sum / sorted.length,
    p50: percentile(sorted, 0.5),
    p95: percentile(sorted, 0.95),
    p99: percentile(sorted, 0.99),
  };
}

function emptyBucket() {
  return {
    requests: 0,
    ok: 0,
    expected: 0,
    errors: 0,
    saturated: 0,
    bytes: 0,
    statuses: new Map(),
    errorKinds: new Map(),
    latency: { samples: [], cap: 0 },
    total: { samples: [], cap: 0 },
  };
}

function pushSample(bucket, value) {
  bucket.samples.push(value);
  if (bucket.samples.length > bucket.cap) {
    // Deterministic downsampling: keep every other sample.
    bucket.samples = bucket.samples.filter((_, index) => index % 2 === 0);
  }
}

function bump(map, key) {
  map.set(key, (map.get(key) ?? 0) + 1);
}

function bucketSnapshot(bucket) {
  const statuses = Object.fromEntries(
    [...bucket.statuses.entries()].sort((a, b) => a[0] - b[0]),
  );
  const errorKinds = Object.fromEntries(
    [...bucket.errorKinds.entries()].sort((a, b) => a[0].localeCompare(b[0])),
  );
  const latency = summarizeSamples(bucket.latency.samples);
  const total = summarizeSamples(bucket.total.samples);
  return {
    requests: bucket.requests,
    ok: bucket.ok,
    expected: bucket.expected,
    errors: bucket.errors,
    errorRate: bucket.requests === 0 ? 0 : bucket.errors / bucket.requests,
    saturated: bucket.saturated,
    bytes: bucket.bytes,
    statuses,
    errorKinds,
    latency,
    total,
  };
}

export class Metrics {
  /** @param {{ maxSamplesPerOp?: number }} options */
  constructor({ maxSamplesPerOp = 50_000 } = {}) {
    this.maxSamplesPerOp = maxSamplesPerOp;
    this.ops = new Map();
    this.scenarios = new Map();
    this.totals = emptyBucket();
    this.totals.latency.cap = maxSamplesPerOp;
    this.totals.total.cap = maxSamplesPerOp;
  }

  #bucket(map, key) {
    let bucket = map.get(key);
    if (!bucket) {
      bucket = emptyBucket();
      bucket.latency.cap = this.maxSamplesPerOp;
      bucket.total.cap = this.maxSamplesPerOp;
      map.set(key, bucket);
    }
    return bucket;
  }

  #apply(bucket, result, expectedStatuses) {
    const status = Number.isInteger(result.status) ? result.status : 0;
    const networkError = Boolean(result.error);
    const expected = !networkError && expectedStatuses.includes(status);
    const ok = !networkError && status >= 200 && status < 400;

    bucket.requests += 1;
    if (ok) bucket.ok += 1;
    if (expected) bucket.expected += 1;
    if (expected && status >= 400) bucket.saturated += 1;
    if (!expected) bucket.errors += 1;
    if (Number.isFinite(result.bytes)) bucket.bytes += result.bytes;

    bump(bucket.statuses, status);
    if (!expected) {
      const kind = networkError
        ? `network:${result.error.code ?? 'ERROR'}`
        : `http:${status}`;
      bump(bucket.errorKinds, kind);
    }

    if (Number.isFinite(result.ttfbMs)) {
      pushSample(bucket.latency, result.ttfbMs);
    }
    if (Number.isFinite(result.totalMs)) {
      pushSample(bucket.total, result.totalMs);
    }
  }

  /**
   * Record one request.
   *
   * `latency` is time-to-first-byte (response headers); `total` is the full
   * body read. Thresholds apply to TTFB.
   *
   * @param {{
   *   scenario: string,
   *   op: string,
   *   result: object,
   *   expectedStatuses?: number[],
   * }} input
   */
  observe({ scenario, op, result, expectedStatuses = [200, 201, 202, 204, 206] }) {
    this.#apply(this.#bucket(this.ops, `${scenario}/${op}`), result, expectedStatuses);
    this.#apply(this.#bucket(this.scenarios, scenario), result, expectedStatuses);
    this.#apply(this.totals, result, expectedStatuses);
    const key = `${scenario}/${op}`;
    const bucket = this.ops.get(key);
    bucket.scenario = scenario;
    bucket.op = op;
  }

  snapshot() {
    const ops = [...this.ops.values()]
      .map((bucket) => ({
        scenario: bucket.scenario ?? '',
        op: bucket.op ?? '',
        ...bucketSnapshot(bucket),
      }))
      .sort((a, b) =>
        a.scenario === b.scenario
          ? a.op.localeCompare(b.op)
          : a.scenario.localeCompare(b.scenario),
      );

    const scenarios = [...this.scenarios.entries()]
      .map(([name, bucket]) => ({ scenario: name, ...bucketSnapshot(bucket) }))
      .sort((a, b) => a.scenario.localeCompare(b.scenario));

    return {
      totals: bucketSnapshot(this.totals),
      scenarios,
      ops,
    };
  }
}
