/**
 * Typed errors shared by the load harness.
 *
 * Exit-code contract (see `run.mjs`):
 *   0 — completed, thresholds met
 *   1 — completed, thresholds breached or a scenario failed mid-run
 *   2 — could not run: bad config, unsafe target, unreachable server, no targets
 */

/** Bad configuration, unsafe target, or unusable discovery result. */
export class SetupError extends Error {
  constructor(message) {
    super(message);
    this.name = 'SetupError';
  }
}

/** A scenario has no usable target (e.g. no remuxable item in the library). */
export class TargetError extends Error {
  constructor(message) {
    super(message);
    this.name = 'TargetError';
  }
}

/** A scenario was asked to do something the operator has not opted into. */
export class PolicyError extends Error {
  constructor(message) {
    super(message);
    this.name = 'PolicyError';
  }
}

/** An HTTP response the scenario did not expect. */
export class HttpError extends Error {
  constructor(method, url, status, detail) {
    super(
      `${method} ${url} returned ${status}${detail ? `: ${detail}` : ''}`,
    );
    this.name = 'HttpError';
    this.status = status;
    this.url = url;
  }
}
