// H0 bench: a small jest-compatible test runner for the Exercism JavaScript exercises, so their
// *.spec.js files run on plain Node (no npm packages, nothing installed). It covers what the
// bench's exercises use: describe/test/xtest/it, beforeEach/afterEach, and expect with
// toEqual, toStrictEqual, toBe, toThrow, toBeCloseTo, toBeNull, toBeUndefined, toBeDefined,
// toBeTruthy, toBeFalsy, toBeInstanceOf, toMatch, toContain, toHaveLength and `.not`.
// Like the polyglot benchmark, skipped tests (xtest) run too.
//
// Used through run-tests.mjs (copied next to the exercise):  node run-tests.mjs

// ---- module resolution: the specs import './name' without the .js ---------------------------
export async function resolve(specifier, context, next) {
  try {
    return await next(specifier, context);
  } catch (e) {
    if (specifier.startsWith('.') && !/\.[cm]?js$/.test(specifier)) {
      return next(`${specifier}.js`, context);
    }
    throw e;
  }
}

// ---- the runner ------------------------------------------------------------------------------
const tests = [];
const path = [];
const hooks = [{ before: [], after: [] }];

function addTest(name, fn) {
  tests.push({ name: [...path, name].join(' > '), fn, hooks: hooks.map((h) => h) });
}

const g = globalThis;
g.describe = (name, fn) => {
  path.push(name);
  hooks.push({ before: [], after: [] });
  try {
    fn();
  } finally {
    hooks.pop();
    path.pop();
  }
};
g.xdescribe = g.describe;
g.test = g.it = g.xtest = g.xit = addTest;
g.test.skip = g.test.only = addTest;
g.beforeEach = (fn) => hooks[hooks.length - 1].before.push(fn);
g.afterEach = (fn) => hooks[hooks.length - 1].after.push(fn);

function equal(a, b, strict) {
  if (Object.is(a, b)) return true;
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  if (strict && Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
  if (a instanceof Date && b instanceof Date) return a.getTime() === b.getTime();
  if (a instanceof Map && b instanceof Map) {
    return a.size === b.size && [...a].every(([k, v]) => b.has(k) && equal(v, b.get(k), strict));
  }
  if (a instanceof Set && b instanceof Set) {
    return a.size === b.size && [...a].every((v) => b.has(v));
  }
  const keys = (o) => Object.keys(o).filter((k) => strict || o[k] !== undefined);
  const ka = keys(a);
  const kb = keys(b);
  if (ka.length !== kb.length) return false;
  return ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && equal(a[k], b[k], strict));
}

const show = (v) => {
  try {
    return typeof v === 'string' ? JSON.stringify(v) : JSON.stringify(v) ?? String(v);
  } catch {
    return String(v);
  }
};

function thrownMatches(err, expected) {
  if (expected === undefined) return true;
  const message = err && err.message !== undefined ? String(err.message) : String(err);
  if (typeof expected === 'string') return message.includes(expected);
  if (expected instanceof RegExp) return expected.test(message);
  if (expected instanceof Error) return message === expected.message;
  if (typeof expected === 'function') return err instanceof expected;
  return false;
}

g.expect = (actual) => {
  const make = (negate) => {
    const check = (pass, text) => {
      if (pass === negate) throw new Error(`expected ${negate ? 'not ' : ''}${text}`);
    };
    return {
      toEqual: (e) => check(equal(actual, e, false), `${show(actual)} to equal ${show(e)}`),
      toStrictEqual: (e) => check(equal(actual, e, true), `${show(actual)} to strictly equal ${show(e)}`),
      toBe: (e) => check(Object.is(actual, e), `${show(actual)} to be ${show(e)}`),
      toBeCloseTo: (e, digits = 2) =>
        check(Math.abs(actual - e) < 10 ** -digits / 2, `${actual} to be close to ${e}`),
      toBeNull: () => check(actual === null, `${show(actual)} to be null`),
      toBeUndefined: () => check(actual === undefined, `${show(actual)} to be undefined`),
      toBeDefined: () => check(actual !== undefined, 'a defined value'),
      toBeTruthy: () => check(Boolean(actual), `${show(actual)} to be truthy`),
      toBeFalsy: () => check(!actual, `${show(actual)} to be falsy`),
      toBeInstanceOf: (c) => check(actual instanceof c, `an instance of ${c && c.name}`),
      toMatch: (r) =>
        check(typeof r === 'string' ? String(actual).includes(r) : r.test(String(actual)), `${show(actual)} to match ${r}`),
      toContain: (x) => check(actual != null && actual.includes(x), `${show(actual)} to contain ${show(x)}`),
      toHaveLength: (n) => check(actual != null && actual.length === n, `length ${n}, got ${actual && actual.length}`),
      toThrow: (e) => {
        let threw = false;
        let err;
        try {
          actual();
        } catch (x) {
          threw = true;
          err = x;
        }
        check(threw && thrownMatches(err, e), `to throw ${e === undefined ? '' : show(e && e.message !== undefined ? e.message : e)}${threw ? `, threw ${show(err && err.message)}` : ', threw nothing'}`);
      },
    };
  };
  const m = make(false);
  m.toThrowError = m.toThrow;
  m.not = make(true);
  m.not.toThrowError = m.not.toThrow;
  return m;
};

g.__runJestShim = async () => {
  let passed = 0;
  let failed = 0;
  for (const t of tests) {
    try {
      for (const h of t.hooks) for (const f of h.before) await f();
      await t.fn();
      for (const h of [...t.hooks].reverse()) for (const f of h.after) await f();
      passed += 1;
      console.log(`PASS ${t.name}`);
    } catch (e) {
      failed += 1;
      console.log(`FAIL ${t.name}: ${e && e.message ? e.message : e}`);
    }
  }
  console.log(`\n${passed} passed, ${failed} failed, ${tests.length} total`);
  return failed === 0 && tests.length > 0;
};
