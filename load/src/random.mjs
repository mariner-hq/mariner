/**
 * Deterministic PRNG for target/seek selection.
 *
 * The same `seed` + config + library contents produce the same request
 * sequence (modulo scheduling), which is what makes two runs comparable.
 * mulberry32 is intentionally small and dependency-free.
 */

/**
 * @param {number} seed
 * @returns {() => number} a function returning floats in [0, 1)
 */
export function mulberry32(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * @param {number} seed
 */
export function createRandom(seed) {
  const next = mulberry32(seed);

  return {
    float: next,

    /** Integer in [0, maxExclusive). */
    int(maxExclusive) {
      if (!Number.isInteger(maxExclusive) || maxExclusive <= 0) {
        throw new RangeError(`int() needs a positive integer, got ${maxExclusive}`);
      }
      return Math.floor(next() * maxExclusive);
    },

    /** Float in [min, max). */
    range(min, max) {
      return min + next() * (max - min);
    },

    /** A deterministic element, or `undefined` for an empty list. */
    pick(list) {
      if (list.length === 0) return undefined;
      return list[Math.floor(next() * list.length)];
    },
  };
}
