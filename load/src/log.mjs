/** Tiny stderr logger (stdout stays clean for the summary table). */

export function createLogger({ verbose = false } = {}) {
  const write = (level, message) => {
    process.stderr.write(`[load] ${level} ${message}\n`);
  };
  return {
    info: (message) => write('info', message),
    warn: (message) => write('warn', message),
    error: (message) => write('error', message),
    debug: (message) => {
      if (verbose) write('debug', message);
    },
  };
}
