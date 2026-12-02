/** Small timing helpers shared by the scenario modules. */

/** @param {number} ms */
export function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, Math.max(0, Math.floor(ms))));
}

/**
 * Resolve a scenario's absolute end timestamp.
 *
 * Mixed runs pass a shared `endAt` so every worker stops together; a
 * standalone scenario derives it from its own duration.
 *
 * @param {number | undefined} endAt
 * @param {number} durationSeconds
 */
export function resolveEndAt(endAt, durationSeconds) {
  if (typeof endAt === 'number' && Number.isFinite(endAt)) return endAt;
  const seconds =
    typeof durationSeconds === 'number' && Number.isFinite(durationSeconds)
      ? durationSeconds
      : 0;
  return performance.now() + Math.max(0, seconds) * 1000;
}

/** @param {number} endAt */
export function hasTimeLeft(endAt) {
  return performance.now() < endAt;
}

/** @param {number} endAt */
export function remainingMs(endAt) {
  return Math.max(0, endAt - performance.now());
}
