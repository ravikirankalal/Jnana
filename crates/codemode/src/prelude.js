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
  // The saved code `codemode.run` runs now, innermost last: its calls carry
  // its name, so each step points at the code that made it.
  const savedStack = [];
  const indirectEval = globalThis.eval;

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
    const id = enqueue(tool, json, savedStack.length ? savedStack[savedStack.length - 1] : '');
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

  // A result's rows are keyed by the database's own column names, which
  // Oracle writes in capitals: each row answers to the small letters too
  // (`r.id` for ID), unless another column is spelled that way. The second
  // spelling is not enumerable: JSON and Object.keys show each column once.
  function aliases(v) {
    if (v === null || typeof v !== 'object') return;
    if (Array.isArray(v)) {
      for (const x of v) aliases(x);
      return;
    }
    // Only a typed result says whether its rows were cut.
    if (Array.isArray(v.rows) && Array.isArray(v.columns) && typeof v.rows_truncated === 'boolean') {
      const lower = v.columns.map(function (n) { return String(n).toLowerCase(); });
      const names = v.columns.filter(function (n, i) {
        return lower[i] !== n && lower.indexOf(lower[i]) === lower.lastIndexOf(lower[i]);
      });
      // One prototype holds them for all of a result's rows: a pair of
      // functions per column, not per cell.
      if (names.length > 0) {
        const small = Object.create(Object.prototype);
        for (const n of names) {
          Object.defineProperty(small, String(n).toLowerCase(), {
            get: function () { return this[n]; },
            set: function (x) { this[n] = x; },
            enumerable: false,
            configurable: true,
          });
        }
        for (const row of v.rows) Object.setPrototypeOf(row, small);
      }
    }
    for (const k of Object.keys(v)) {
      if (k !== 'rows') aliases(v[k]);
    }
  }

  function answer(raw) {
    const o = JSON.parse(raw);
    if (o.ok) return o.value;
    throw new JnanaError(o.error.code, o.error.message, o.error.hint, o.error.data);
  }

  const codemode = {
    search: async function (query) { return answer(search(String(query === undefined ? '' : query))); },
    describe: async function (path) { return answer(describe(String(path === undefined ? '' : path))); },
    // Saved code (each is a step, like any jnana.* call).
    // Names go as given: Jnana refuses one that isn't a string (never
    // "[object Object]").
    // The code to keep is the `code` argument, exactly as given (never this
    // run's own source); Jnana refuses a missing or non-string one.
    save: function (name, a) {
      return call('codemode.save', {
        name: name,
        code: a ? a.code : undefined,
        description: a && a.description !== undefined ? String(a.description) : '',
      });
    },
    list: function () { return call('codemode.list', {}); },
    get: function (name) { return call('codemode.get', { name: name }); },
    remove: function (name) { return call('codemode.remove', { name: name }); },
    run: async function (name, input) {
      // Saved code that runs a piece already running (itself, or a cycle)
      // would never end: refused, naming the chain, before anything runs.
      if (savedStack.indexOf(String(name)) !== -1) {
        const chain = savedStack.slice(savedStack.indexOf(String(name))).concat([String(name)]);
        throw new JnanaError(
          'recursion',
          'Saved code ' + JSON.stringify(String(name)) + ' is already running in this run, so running it again would never end: ' +
            chain.map(function (n) { return JSON.stringify(n); }).join(' -> ') + '. Nothing was run.',
          'save code that does not call codemode.run on a name on its own call chain'
        );
      }
      const got = await call('codemode.run', { name: name });
      let fn;
      try {
        fn = indirectEval('(' + got.code + ')');
      } catch (e) {
        throw new JnanaError('code_error', 'The saved code ' + JSON.stringify(String(name)) + ' does not compile: ' + e.message);
      }
      if (typeof fn !== 'function') {
        throw new JnanaError('bad_code', 'The saved code ' + JSON.stringify(String(name)) + ' is not a function');
      }
      savedStack.push(String(name));
      try {
        return await fn(input);
      } finally {
        savedStack.pop();
      }
    },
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
      const value = JSON.parse(raw);
      aliases(value);
      p.resolve(value);
    } else {
      const e = JSON.parse(raw);
      p.reject(new JnanaError(e.code, e.message, e.hint, e.data));
    }
  };
})(globalThis.__jnana_natives, globalThis.__jnana_tools);
