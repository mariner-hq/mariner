/**
 * Authentication and server-cap discovery.
 *
 * Mariner uses a session cookie (`mariner_session`). The login body also
 * carries the token, so the harness sends it as a cookie header exactly like
 * the API guide describes.
 */

import { SetupError } from './errors.mjs';

/**
 * @param {import('./http-client.mjs').HttpClient} client
 * @param {{ username: string, password: string }} credentials
 */
export async function login(client, credentials) {
  if (!credentials.username || !credentials.password) {
    throw new SetupError(
      'credentials.username and credentials.password are required ' +
        '(config file, MARINER_LOAD_USERNAME/MARINER_LOAD_PASSWORD, or --username/--password)',
    );
  }

  const response = await client.request({
    method: 'POST',
    path: '/api/v1/auth/login',
    body: {
      username: credentials.username,
      password: credentials.password,
    },
  });

  if (response.status !== 200 || !response.json?.token) {
    const detail =
      response.error?.message ??
      response.json?.message ??
      (response.status === 401
        ? 'invalid credentials'
        : response.status === 429
          ? 'login rate-limited — wait and retry'
          : `unexpected status ${response.status}`);
    throw new SetupError(`login failed: ${detail}`);
  }

  const token = response.json.token;
  const user = response.json.user ?? {};
  return {
    token,
    cookie: `mariner_session=${token}`,
    user: {
      id: user.id ?? null,
      username: user.username ?? credentials.username,
      displayName: user.display_name ?? null,
      isAdmin: user.is_admin === true,
    },
  };
}

function positiveInteger(value) {
  const n = Number(value);
  return Number.isInteger(n) && n >= 1 && n <= 64 ? n : null;
}

/**
 * Effective session caps. Server settings win when the caller is an admin;
 * otherwise config values (or the documented defaults) are used.
 *
 * Defaults mirror `HlsConfig` / `RemuxConfig` in `crates/media/src/config.rs`:
 *   hls.max_concurrent_sessions = 1
 *   hls.max_sessions_per_user   = 1
 *   remux.max_concurrent        = 2
 *
 * @param {{
 *   client: import('./http-client.mjs').HttpClient,
 *   isAdmin: boolean,
 *   config: object,
 * }} input
 */
export async function resolveSessionCaps({ client, isAdmin, config }) {
  let server = null;
  let source = 'defaults';

  if (isAdmin) {
    const response = await client.request({ path: '/api/v1/settings' });
    if (response.status === 200 && Array.isArray(response.json?.editable)) {
      const values = new Map(
        response.json.editable.map((entry) => [entry.key, entry.value]),
      );
      server = {
        hlsMaxConcurrent: positiveInteger(values.get('hls.max_concurrent_sessions')),
        hlsMaxPerUser: positiveInteger(values.get('hls.max_sessions_per_user')),
        remuxMaxConcurrent: positiveInteger(values.get('remux.max_concurrent')),
      };
      source = 'server:/api/v1/settings';
    }
  }

  const configured = config.sessionCaps ?? {};
  const pick = (serverValue, configValue, fallback) =>
    serverValue ??
    positiveInteger(configValue) ??
    fallback;

  const caps = {
    hlsMaxConcurrent: pick(server?.hlsMaxConcurrent, configured.hlsMaxConcurrent, 1),
    hlsMaxPerUser: pick(server?.hlsMaxPerUser, configured.hlsMaxPerUser, 1),
    remuxMaxConcurrent: pick(server?.remuxMaxConcurrent, configured.remuxMaxConcurrent, 2),
    source,
  };

  const hasConfiguredCaps = [
    configured.hlsMaxConcurrent,
    configured.hlsMaxPerUser,
    configured.remuxMaxConcurrent,
  ].some((value) => positiveInteger(value) !== null);
  if (source !== 'server:/api/v1/settings' && hasConfiguredCaps) {
    caps.source = 'config';
  }
  return caps;
}
