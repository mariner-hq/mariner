/** Run-environment capture and command-line reconstruction. */

import os from 'node:os';

/** Quote one argv element for a copy-pasteable command line. */
export function shellQuote(value) {
  if (/^[A-Za-z0-9_./:@%+=,-]+$/.test(value)) return value;
  return `'${value.replaceAll("'", "'\\''")}'`;
}

/**
 * The exact command that produced this run, minus nothing — the config path
 * is recorded, not its contents, so secrets stay out of the summary.
 * @param {string[]} argv
 */
export function formatCommand(argv) {
  return argv.map(shellQuote).join(' ');
}

export function captureEnvironment() {
  const cpus = os.cpus();
  return {
    node: process.version,
    platform: process.platform,
    arch: process.arch,
    release: os.release(),
    cpuModel: cpus[0]?.model ?? 'unknown',
    cpuCount: cpus.length,
    totalMemoryBytes: os.totalmem(),
    hostname: os.hostname(),
  };
}
