#!/usr/bin/env node
/**
 * Mariner load harness — entry point.
 *
 * Usage: node load/run.mjs <command> [options]
 * Commands: health, discover, direct, remux, hls, seek, browse, search, jobs, mixed
 * Options:  --help
 */

import { main } from './src/cli.mjs';

main(process.argv.slice(2))
  .then((code) => {
    process.exitCode = code;
  })
  .catch((error) => {
    process.stderr.write(`[load] fatal ${error?.stack ?? error}\n`);
    process.exitCode = 1;
  });
