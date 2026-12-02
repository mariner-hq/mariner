/** Target validation — the harness must not accidentally flood a stranger. */

import { SetupError } from './errors.mjs';

/**
 * @param {string} baseUrl
 * @param {{ allowRemote?: boolean }} safety
 * @returns {URL}
 */
export function assertSafeTarget(baseUrl, safety) {
  const url = new URL(baseUrl);
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new SetupError(`baseUrl must be http or https, got ${url.protocol}`);
  }
  if (url.username || url.password) {
    throw new SetupError('baseUrl must not embed credentials; use credentials.* instead');
  }

  const host = url.hostname.toLowerCase();
  const loopback =
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host === '::1' ||
    host === '[::1]' ||
    /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(host);

  if (!loopback && safety.allowRemote !== true) {
    throw new SetupError(
      `refusing to load-test non-loopback target "${host}". ` +
        'Set safety.allowRemote=true (or pass --allow-remote) only when you own the instance.',
    );
  }
  return url;
}
