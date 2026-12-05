declare module "node:test" {
  export interface TestContext {
    readonly name: string;
    test(name: string, fn: (t: TestContext) => void | Promise<void>): Promise<void>;
    skip(message?: string): void;
    todo(message?: string): void;
    diagnostic(message: string): void;
  }

  export interface TestOptions {
    concurrency?: number | boolean;
    only?: boolean;
    signal?: AbortSignal;
    skip?: boolean | string;
    todo?: boolean | string;
    timeout?: number;
  }

  export type TestFn = (t: TestContext) => void | Promise<void>;

  export interface TestFunction {
    (name: string, fn: TestFn): Promise<void>;
    (name: string, options: TestOptions, fn: TestFn): Promise<void>;
    skip(name: string, fn?: TestFn): Promise<void>;
    todo(name: string, fn?: TestFn): Promise<void>;
    only(name: string, fn?: TestFn): Promise<void>;
  }

  export const test: TestFunction;
  export const it: TestFunction;
  export const describe: TestFunction;
  export function before(fn: () => void | Promise<void>): void;
  export function after(fn: () => void | Promise<void>): void;
  export function beforeEach(fn: () => void | Promise<void>): void;
  export function afterEach(fn: () => void | Promise<void>): void;
  export default test;
}

declare module "node:assert/strict" {
  export function ok(value: unknown, message?: string | Error): asserts value;
  export function equal<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
  export function notEqual(actual: unknown, expected: unknown, message?: string | Error): void;
  export function strictEqual<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
  export function notStrictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
  export function deepEqual<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
  export function notDeepEqual(actual: unknown, expected: unknown, message?: string | Error): void;
  export function deepStrictEqual<T>(actual: unknown, expected: T, message?: string | Error): asserts actual is T;
  export function notDeepStrictEqual(actual: unknown, expected: unknown, message?: string | Error): void;
  export function match(value: string, regExp: RegExp, message?: string | Error): void;
  export function doesNotMatch(value: string, regExp: RegExp, message?: string | Error): void;
  export function throws(
    fn: () => unknown,
    error?: RegExp | Function | Object | Error,
    message?: string | Error,
  ): void;
  export function doesNotThrow(fn: () => unknown, message?: string | Error): void;
  export function rejects(
    asyncFn: (() => Promise<unknown>) | Promise<unknown>,
    error?: RegExp | Function | Object | Error,
    message?: string | Error,
  ): Promise<void>;
  export function doesNotReject(
    asyncFn: (() => Promise<unknown>) | Promise<unknown>,
    message?: string | Error,
  ): Promise<void>;
  export function fail(message?: string | Error): never;

  const assertStrict: {
    (value: unknown, message?: string | Error): asserts value;
    ok: typeof ok;
    equal: typeof equal;
    notEqual: typeof notEqual;
    strictEqual: typeof strictEqual;
    notStrictEqual: typeof notStrictEqual;
    deepEqual: typeof deepEqual;
    notDeepEqual: typeof notDeepEqual;
    deepStrictEqual: typeof deepStrictEqual;
    notDeepStrictEqual: typeof notDeepStrictEqual;
    match: typeof match;
    doesNotMatch: typeof doesNotMatch;
    throws: typeof throws;
    doesNotThrow: typeof doesNotThrow;
    rejects: typeof rejects;
    doesNotReject: typeof doesNotReject;
    fail: typeof fail;
  };
  export default assertStrict;
}
