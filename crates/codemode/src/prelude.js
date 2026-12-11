// Code mode's prelude: builds `jnana`, `codemode`, `console` and `JnanaError`
// from the engine's hidden natives, then removes the natives from the global
// object. Its completion value is the settle function the engine calls when a
// host call answers.
(function (natives, toolNames) {
  'use strict';
  const enqueue = natives.enqueue;
  const log = natives.log;
  const search = natives.search;
  const describe = natives.describe;
  const pending = new Map();

  class JnanaError extends Error {
    constructor(code, message, hint, data) {
      super(message);
      this.name = 'JnanaError';
      this.code = code;
      if (hint !== undefined && hint !== null) this.hint = hint;
      if (data !== undefined && data !== null) this.data = data;
    }
  }

  function call(tool, args) {
    let json;
    try {
      json = JSON.stringify(args === undefined ? {} : args);
    } catch (e) {
      return Promise.reject(new JnanaError('bad_args', 'The arguments to jnana.' + tool + ' are not JSON: ' + e.message));
    }
    if (json === undefined) json = '{}';
    const id = enqueue(tool, json);
    return new Promise(function (resolve, reject) {
      pending.set(id, { resolve: resolve, reject: reject });
    });
  }

  const jnana = {};
  for (const name of toolNames) {
    Object.defineProperty(jnana, name, {
      value: function (args) { return call(name, args); },
      enumerable: true,
    });
  }

  function answer(raw) {
    const o = JSON.parse(raw);
    if (o.ok) return o.value;
    throw new JnanaError(o.error.code, o.error.message, o.error.hint, o.error.data);
  }

  const codemode = {
    search: async function (query) { return answer(search(String(query === undefined ? '' : query))); },
    describe: async function (path) { return answer(describe(String(path === undefined ? '' : path))); },
  };

  function fmt(a) {
    if (typeof a === 'string') return a;
    if (a instanceof Error) return String(a);
    try {
      const s = JSON.stringify(a);
      return s === undefined ? String(a) : s;
    } catch (e) {
      return String(a);
    }
  }
  function line() { log(Array.prototype.map.call(arguments, fmt).join(' ')); }
  const console = { log: line, info: line, warn: line, error: line, debug: line };

  const g = globalThis;
  for (const k of ['__jnana_natives', '__jnana_tools']) delete g[k];
  Object.defineProperty(g, 'jnana', { value: Object.freeze(jnana), enumerable: false });
  Object.defineProperty(g, 'codemode', { value: Object.freeze(codemode), enumerable: false });
  Object.defineProperty(g, 'console', { value: Object.freeze(console), enumerable: false, writable: true, configurable: true });
  Object.defineProperty(g, 'JnanaError', { value: JnanaError, enumerable: false });

  return function settle(id, ok, raw) {
    const p = pending.get(id);
    if (!p) return;
    pending.delete(id);
    if (ok) {
      p.resolve(JSON.parse(raw));
    } else {
      const e = JSON.parse(raw);
      p.reject(new JnanaError(e.code, e.message, e.hint, e.data));
    }
  };
})(globalThis.__jnana_natives, globalThis.__jnana_tools);
