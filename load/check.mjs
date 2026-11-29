#!/usr/bin/env node
/**
 * Syntax check every harness module with `node --check`.
 *
 * `node --check` parses one file; this walks the tree so a typo in a module
 * that no test imports still fails fast. No external linter is required.
 */

import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.dirname(fileURLToPath(import.meta.url));
const skipDirs = new Set(['node_modules', 'results', 'results-arm64']);

function collect(dir, files = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!skipDirs.has(entry.name)) collect(path.join(dir, entry.name), files);
    } else if (entry.isFile() && entry.name.endsWith('.mjs')) {
      files.push(path.join(dir, entry.name));
    }
  }
  return files;
}

const files = collect(root).sort();
let failed = 0;
for (const file of files) {
  const result = spawnSync(process.execPath, ['--check', file], {
    encoding: 'utf8',
  });
  if (result.status !== 0) {
    failed += 1;
    process.stderr.write(result.stderr);
    process.stderr.write(`check failed: ${path.relative(root, file)}\n`);
  }
}

if (failed > 0) {
  process.stderr.write(`${failed} file(s) failed syntax check\n`);
  process.exit(1);
}
console.log(`checked ${files.length} module(s): OK`);
