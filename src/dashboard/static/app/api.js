// API client: timeouts, typed errors, request de-duplication, cancellation, and a cache that is
// cleared whenever the index changes (see main.js health polling).
import { useEffect, useRef, useState } from './lib.js';
import { getState, useStore } from './store.js';

export class ApiError extends Error {
  constructor(status, code, message, body) {
    super(message);
    this.status = status; this.code = code; this.body = body;
  }
}

const cache = new Map();   // key -> { promise, data }
const TIMEOUT_MS = 20000;

export function buildUrl(path, params) {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params || {})) if (v !== undefined && v !== null && v !== '') q.set(k, String(v));
  const s = q.toString();
  return s ? `${path}?${s}` : path;
}

export async function fetchJSON(url, { signal, timeout = TIMEOUT_MS } = {}) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(new DOMException('timeout', 'TimeoutError')), timeout);
  const onAbort = () => ctl.abort(signal.reason);
  if (signal) { if (signal.aborted) ctl.abort(signal.reason); else signal.addEventListener('abort', onAbort, { once: true }); }
  try {
    let res;
    try {
      res = await fetch(url, { signal: ctl.signal, headers: { Accept: 'application/json' }, credentials: 'same-origin' });
    } catch (e) {
      if (ctl.signal.reason && ctl.signal.reason.name === 'TimeoutError') throw new ApiError(0, 'timeout', 'The dashboard server took too long to answer.');
      if (e.name === 'AbortError') throw e;
      throw new ApiError(0, 'offline', 'Could not reach the dashboard server. Is `ariadne dash` still running?');
    }
    let body = null;
    const text = await res.text();
    try { body = text ? JSON.parse(text) : null; } catch (_) { body = null; }
    if (!res.ok) throw new ApiError(res.status, body && body.code, (body && body.message) || `Request failed (${res.status}).`, body);
    if (body === null) throw new ApiError(res.status, 'bad_json', 'The server returned an unreadable response.');
    return body;
  } finally {
    clearTimeout(timer);
    if (signal) signal.removeEventListener('abort', onAbort);
  }
}

/** Cached GET. Concurrent callers share one request; failures are not cached. */
export function getJSON(path, params) {
  const url = buildUrl(path, params);
  const key = `${getState().dataVersion}|${url}`;
  const hit = cache.get(key);
  if (hit) return hit.data !== undefined ? Promise.resolve(hit.data) : hit.promise;
  const promise = fetchJSON(url).then(
    data => { cache.set(key, { data }); return data; },
    err => { cache.delete(key); throw err; },
  );
  cache.set(key, { promise });
  return promise;
}

export function peek(path, params) {
  const hit = cache.get(`${getState().dataVersion}|${buildUrl(path, params)}`);
  return hit ? hit.data : undefined;
}

export function clearCache() { cache.clear(); }

/**
 * Fetch inside a component. Keeps the previous data while a new request is in flight
 * (no flashing), cancels stale requests, and refetches when the index changes.
 * Pass path=null to skip.
 */
export function useApi(path, params) {
  const version = useStore(s => s.dataVersion);
  const url = path ? buildUrl(path, params) : null;
  const [st, setSt] = useState(() => ({ data: url ? peek(path, params) : undefined, error: null, loading: !!url && peek(path, params) === undefined }));
  const [nonce, setNonce] = useState(0);
  const alive = useRef(true);
  useEffect(() => () => { alive.current = false; }, []);
  useEffect(() => {
    if (!url) { setSt({ data: undefined, error: null, loading: false }); return undefined; }
    const cached = peek(path, params);
    if (cached !== undefined) { setSt({ data: cached, error: null, loading: false }); return undefined; }
    let cancelled = false;
    setSt(s => ({ data: s.data, error: null, loading: true }));
    getJSON(path, params).then(
      data => { if (!cancelled && alive.current) setSt({ data, error: null, loading: false }); },
      error => { if (!cancelled && alive.current && error.name !== 'AbortError') setSt(s => ({ data: s.data, error, loading: false })); },
    );
    return () => { cancelled = true; };
  }, [url, version, nonce]);
  return { ...st, reload: () => { cache.delete(`${getState().dataVersion}|${url}`); setNonce(n => n + 1); } };
}
