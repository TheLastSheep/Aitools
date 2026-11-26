(function () {
  'use strict';

  const task = globalThis.__aitools_fetch_task_op;
  const hostCall = globalThis.__aitools_host_bridge_op;
  const schedule = globalThis.setTimeout;
  const unschedule = globalThis.clearTimeout;
  delete globalThis.__aitools_fetch_task_op;

  const signals = new WeakMap();
  const controllerToken = {};
  const pollIntervalMs = 5;

  /** A controller-owned signal with a stable abort state. */
  class AbortSignal {
    constructor(token) {
      if (token !== controllerToken) throw new TypeError('Illegal constructor');
      signals.set(this, { aborted: false, reason: undefined, waiting: new Set() });
    }
    get aborted() { return signals.get(this).aborted; }
    get reason() { return signals.get(this).reason; }
    throwIfAborted() { if (this.aborted) throw this.reason; }
  }

  /** Cancels the JS wait without retrying the native request.
   * @example
   * const controller = new AbortController();
   * const timer = setTimeout(() => controller.abort(), 5000);
   * await fetch(url, { signal: controller.signal }).finally(() => clearTimeout(timer));
   */
  class AbortController {
    #signal = new AbortSignal(controllerToken);
    get signal() { return this.#signal; }

    abort(reason) {
      const state = signals.get(this.#signal);
      if (state.aborted) return;
      state.aborted = true;
      if (reason === undefined) {
        reason = new Error('The operation was aborted');
        reason.name = 'AbortError';
      }
      state.reason = reason;
      for (const cancel of state.waiting) cancel();
      state.waiting.clear();
    }
  }

  function unwrap(raw) {
    const reply = JSON.parse(raw);
    if (reply.ok === true) return reply.data;
    const error = new Error(String(reply.error || 'preload HTTP failed'));
    if (reply.code) error.code = String(reply.code);
    throw error;
  }

  function requestWithSignal(payload, state) {
    if (state.aborted) return Promise.reject(state.reason);
    return new Promise((resolve, reject) => {
      const id = unwrap(task('start', 0, payload));
      let timer;
      function cleanUp() {
        unschedule(timer);
        state.waiting.delete(cancel);
      }
      function cancel() {
        cleanUp();
        task('cancel', id, '');
        reject(state.reason);
      }
      function poll() {
        try {
          const reply = task('poll', id, '');
          if (!reply) {
            timer = schedule(poll, pollIntervalMs);
            return;
          }
          cleanUp();
          resolve(unwrap(reply));
        } catch (error) {
          cleanUp();
          task('cancel', id, '');
          reject(error);
        }
      }
      state.waiting.add(cancel);
      timer = schedule(poll, pollIntervalMs);
    });
  }

  /** Fetches using the existing permission-checked native host bridge.
   * @example
   * const result = await (await fetch('http://127.0.0.1:8765/health')).json();
   */
  globalThis.fetch = async function fetch(input, init) {
    const opts = init && typeof init === 'object' ? init : {};
    let url = String(input);
    if (typeof input !== 'string' && input && input.url) url = String(input.url);
    const payload = JSON.stringify({
      url,
      method: String(opts.method || 'GET').toUpperCase(),
      headers: opts.headers || {},
      body: opts.body == null ? null : String(opts.body),
    });
    let response;
    if (opts.signal == null) {
      // Preserve the legacy microtask boundary and synchronous no-signal host call.
      response = await Promise.resolve().then(() => unwrap(hostCall('http/request', payload)));
    } else {
      const signal = signals.get(opts.signal);
      if (!signal) throw new TypeError('fetch signal must be an AbortSignal');
      response = await requestWithSignal(payload, signal);
    }
    const body = response && response.body != null ? String(response.body) : '';
    const status = Number(response && response.status || 200);
    return {
      ok: response && typeof response.ok === 'boolean' ? response.ok : (status >= 200 && status < 300),
      status,
      statusText: String(response && response.statusText || ''),
      url: String(response && response.url || url),
      headers: (response && response.headers) || {},
      text: () => Promise.resolve(body),
      json: () => Promise.resolve().then(() => JSON.parse(body || 'null')),
      arrayBuffer: () => Promise.resolve(new TextEncoder().encode(body).buffer),
    };
  };

  globalThis.AbortSignal = AbortSignal;
  globalThis.AbortController = AbortController;
})();
