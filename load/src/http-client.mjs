/**
 * Minimal promise-based HTTP client on `node:http` / `node:https`.
 *
 * The harness deliberately avoids npm dependencies: the client needs
 * keep-alive connection pooling, precise TTFB measurements, capped body
 * reads (so a server that ignores `Range` cannot fill memory), and
 * per-request headers. That is a small amount of code over the stdlib.
 */

import http from 'node:http';
import https from 'node:https';

const JSON_CONTENT_TYPE = /^application\/(?:[a-z0-9.+-]+\+)?json\b/i;

export class HttpClient {
  /**
   * @param {string} baseUrl origin, e.g. `http://127.0.0.1:7797`
   * @param {{ timeoutMs?: number, maxSockets?: number, insecureTls?: boolean, headers?: Record<string,string> }} options
   */
  constructor(
    baseUrl,
    { timeoutMs = 60_000, maxSockets = 128, insecureTls = false, headers = {} } = {},
  ) {
    const parsed = new URL(baseUrl);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      throw new Error(`baseUrl must be http or https, got ${parsed.protocol}`);
    }
    this.baseUrl = parsed.origin;
    this.protocol = parsed.protocol;
    this.timeoutMs = timeoutMs;
    this.defaultHeaders = {
      'user-agent': 'mariner-load/1',
      accept: '*/*',
      ...headers,
    };

    const agentOptions = {
      keepAlive: true,
      maxSockets,
      maxFreeSockets: Math.min(32, maxSockets),
    };
    this.agent =
      this.protocol === 'https:'
        ? new https.Agent({ ...agentOptions, rejectUnauthorized: !insecureTls })
        : new http.Agent(agentOptions);
  }

  setDefaultHeader(name, value) {
    this.defaultHeaders[name.toLowerCase()] = value;
  }

  /**
   * Perform one request and consume (up to `maxBodyBytes` of) the body.
   *
   * Resolves — it never rejects — with:
   * `{ status, headers, bytes, text, json, truncated, ttfbMs, totalMs, error }`.
   * A transport failure is `status: 0` plus an `error: {code, message}`.
   *
   * @param {{
   *   method?: string,
   *   path?: string,
   *   url?: string,
   *   headers?: Record<string, string>,
   *   body?: unknown,
   *   maxBodyBytes?: number,
   *   signal?: AbortSignal,
   * }} request
   */
  request({
    method = 'GET',
    path,
    url,
    headers = {},
    body,
    maxBodyBytes = 8 * 1024 * 1024,
    signal,
  } = {}) {
    let target;
    try {
      target = url ? new URL(url) : new URL(path ?? '/', `${this.baseUrl}/`);
    } catch (error) {
      return Promise.resolve({
        status: 0,
        headers: {},
        bytes: 0,
        text: null,
        json: null,
        truncated: false,
        ttfbMs: null,
        totalMs: 0,
        error: { code: 'EBADURL', message: String(error.message) },
      });
    }

    const requestHeaders = { ...this.defaultHeaders, ...headers };
    const base = new URL(this.baseUrl);
    if (target.origin !== base.origin) {
      // Pin every request to the configured target. HLS playlists can contain
      // absolute URLs built from the server's `public_url`; a load run must
      // still hit the origin the operator pointed at (and never a stranger).
      target.protocol = base.protocol;
      target.host = base.host;
    }
    let payload;
    if (body !== undefined) {
      payload =
        Buffer.isBuffer(body) || typeof body === 'string'
          ? Buffer.from(body)
          : Buffer.from(JSON.stringify(body));
      if (typeof body !== 'string' && !Buffer.isBuffer(body)) {
        requestHeaders['content-type'] ??= 'application/json';
      }
      requestHeaders['content-length'] = String(payload.length);
    }

    const startedAt = performance.now();
    const transport = target.protocol === 'https:' ? https : http;

    return new Promise((resolve) => {
      let settled = false;
      let ttfbMs = null;

      const finish = (partial) => {
        if (settled) return;
        settled = true;
        if (signal) signal.removeEventListener('abort', onAbort);
        resolve({
          status: 0,
          headers: {},
          bytes: 0,
          text: null,
          json: null,
          truncated: false,
          ttfbMs,
          totalMs: performance.now() - startedAt,
          error: null,
          ...partial,
        });
      };

      const onAbort = () => {
        const error = new Error('request aborted');
        error.code = 'ABORTED';
        req.destroy(error);
      };

      const req = transport.request(
        target,
        {
          method,
          headers: requestHeaders,
          agent: this.agent,
        },
        (res) => {
          ttfbMs = performance.now() - startedAt;
          const chunks = [];
          let bytes = 0;
          let truncated = false;
          const contentType = String(res.headers['content-type'] ?? '');

          const complete = () => {
            const buffer = Buffer.concat(chunks);
            let text = null;
            let json = null;
            if (!truncated && buffer.length > 0) {
              text = buffer.toString('utf8');
              if (JSON_CONTENT_TYPE.test(contentType)) {
                try {
                  json = JSON.parse(text);
                } catch {
                  json = null;
                }
              }
            }
            finish({
              status: res.statusCode ?? 0,
              headers: res.headers,
              bytes,
              text,
              json,
              truncated,
            });
          };

          res.on('data', (chunk) => {
            bytes += chunk.length;
            if (bytes <= maxBodyBytes) {
              chunks.push(chunk);
            } else {
              truncated = true;
              res.destroy();
            }
          });
          res.on('end', complete);
          res.on('close', complete);
          // A destroyed response (truncation) can emit an error after close.
          res.on('error', () => {});
        },
      );

      req.setTimeout(this.timeoutMs, () => {
        const error = new Error(`request timed out after ${this.timeoutMs} ms`);
        error.code = 'ETIMEDOUT';
        req.destroy(error);
      });

      req.on('error', (error) => {
        finish({
          status: 0,
          error: {
            code: typeof error.code === 'string' ? error.code : 'ERROR',
            message: error.message,
          },
        });
      });

      if (signal) {
        if (signal.aborted) {
          onAbort();
        } else {
          signal.addEventListener('abort', onAbort, { once: true });
        }
      }

      if (payload) req.write(payload);
      req.end();
    });
  }

  close() {
    this.agent.destroy();
  }
}
