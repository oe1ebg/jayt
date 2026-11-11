// The API contract (spec/dictionary/binding_api.json) as the tests of the JavaScript package use it: the contract, its named
// samples (built the way the Python tests build them), and the shape checks. The tests do the calling.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import * as jayt from '../../src/index.js';
import type { RadioDocument } from '../../src/index.js';
import { conformanceDir } from './conformance.js';

export interface Arg {
  name: string;
  type: string;
  optional?: boolean;
  default?: unknown;
  example?: unknown;
  requires?: string[];
}
export interface Result {
  type?: string;
  open?: boolean;
  by_arg?: string;
  true?: Result;
  false?: Result;
}
export interface FunctionSpec {
  js_name?: string;
  args: Arg[];
  result: Result;
  errors: string[];
}
export interface Shape {
  keys: Record<string, string>;
  optional_keys?: Record<string, string>;
}
export interface ErrorKind {
  name: string;
  reach: 'function' | 'transport' | 'driver' | 'internal';
  example?: { function: string; args: Record<string, unknown> };
}
export interface Contract {
  samples: Record<string, Record<string, unknown>>;
  error_kinds: ErrorKind[];
  shapes: Record<string, Shape>;
  functions: Record<string, FunctionSpec>;
  actions: { records: Record<string, { keys: Record<string, string> }> };
  machines: {
    members: {
      properties: { name: string; type: string }[];
      methods: { name: string; args: { name: string; type: string }[] }[];
      returns: string;
    };
    classes: Record<string, { radio: string; path: 'read' | 'write'; options: Arg[] }>;
  };
}

export const contract: Contract = JSON.parse(
  readFileSync(path.join(conformanceDir, '..', 'spec', 'dictionary', 'binding_api.json'), 'utf-8'),
) as Contract;

export const camel = (s: string): string => s.replace(/_([a-z0-9])/g, (_, c: string) => c.toUpperCase());
export const jsName = (name: string, f: FunctionSpec): string => f.js_name ?? camel(name);

// ---- samples -----------------------------------------------------------------------------------------------------------------

type Json = Record<string, unknown>;

function setPath(doc: Json, p: string, value: unknown): void {
  const parts = p.split('.');
  let node = doc;
  for (const part of parts.slice(0, -1)) node = node[part] as Json;
  node[parts[parts.length - 1] as string] = value;
}

const cache = new Map<string, unknown>();

function make(r: Record<string, unknown>): unknown {
  switch (r['op']) {
    case 'bytes':
      return Uint8Array.from(r['value'] as number[]);
    case 'zeros':
      return new Uint8Array(r['size'] as number);
    case 'literal':
      return r['value'];
    case 'build':
      return jayt.build(r['document'] as RadioDocument, { region: r['region'] as string }).data;
    case 'export':
      return jayt.exportDocument(sample(r['of'] as string) as Uint8Array, { lossless: Boolean(r['lossless']) });
    case 'xor': {
      const data = Uint8Array.from(sample(r['of'] as string) as Uint8Array);
      data[r['offset'] as number] = (data[r['offset'] as number] as number) ^ (r['mask'] as number);
      return data;
    }
    case 'set': {
      const doc = structuredClone(sample(r['of'] as string)) as Json;
      setPath(doc, r['path'] as string, r['value']);
      return doc;
    }
    default:
      throw new Error(`unknown sample op ${String(r['op'])}`);
  }
}

/** A named sample of the contract (a fresh copy each time). */
export function sample(name: string): unknown {
  if (!cache.has(name)) cache.set(name, make(contract.samples[name] as Record<string, unknown>));
  const v = cache.get(name);
  return v instanceof Uint8Array ? Uint8Array.from(v) : structuredClone(v);
}

/** `{"$sample": name}` replaced by the sample, everywhere in a value. */
export function resolve(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(resolve);
  if (value && typeof value === 'object') {
    const o = value as Json;
    const keys = Object.keys(o);
    if (keys.length === 1 && keys[0] === '$sample') return sample(o['$sample'] as string);
    return Object.fromEntries(Object.entries(o).map(([k, v]) => [k, resolve(v)]));
  }
  return value;
}

export const required = (f: FunctionSpec): Arg[] => f.args.filter((a) => !a.optional);
export const optional = (f: FunctionSpec): Arg[] => f.args.filter((a) => a.optional);

/** The example arguments (contract names): the required ones, plus the optional one `withOptional` and what it requires. */
export function exampleArgs(f: FunctionSpec, withOptional?: string): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const a of required(f)) out[a.name] = resolve(a.example);
  if (withOptional !== undefined) {
    const a = f.args.find((x) => x.name === withOptional) as Arg;
    for (const name of [withOptional, ...(a.requires ?? [])]) {
      out[name] = resolve((f.args.find((x) => x.name === name) as Arg).example);
    }
  }
  return out;
}

/** Call the function of the package with contract-named arguments: required ones positional, optional ones as options. */
export function callFunction(name: string, args: Record<string, unknown>): unknown {
  const f = contract.functions[name] as FunctionSpec;
  const fn = (jayt as unknown as Record<string, (...a: unknown[]) => unknown>)[jsName(name, f)] as (
    ...a: unknown[]
  ) => unknown;
  const positional = required(f).map((a) => args[a.name]);
  const opts = Object.fromEntries(optional(f).filter((a) => a.name in args).map((a) => [camel(a.name), args[a.name]]));
  return fn(...positional, ...(optional(f).length > 0 ? [opts] : []));
}

// ---- shapes ------------------------------------------------------------------------------------------------------------------

const TYPE = /^(bytes\|document|[^[?]+)(\[\])?(\?)?$/;

export function checkType(value: unknown, type: string, where: string): string[] {
  const m = TYPE.exec(type);
  if (!m) return [`${where}: bad type ${type}`];
  const [, base, list, nullable] = m as unknown as [string, string, string | undefined, string | undefined];
  if ((value === null || value === undefined) && nullable) return [];
  if (list) {
    if (!Array.isArray(value)) return [`${where}: not a list`];
    return value.flatMap((v, i) => checkType(v, base, `${where}[${i}]`));
  }
  const is = (ok: boolean, what: string): string[] => (ok ? [] : [`${where}: ${JSON.stringify(value)?.slice(0, 80)} is not ${what}`]);
  const obj = (v: unknown): v is Json => typeof v === 'object' && v !== null && !Array.isArray(v) && !(v instanceof Uint8Array);
  switch (base) {
    case 'string':
      return is(typeof value === 'string', 'a string');
    case 'int':
      return is(Number.isInteger(value), 'an int');
    case 'number':
      return is(typeof value === 'number', 'a number');
    case 'bool':
      return is(typeof value === 'boolean', 'a bool');
    case 'bytes':
      return is(value instanceof Uint8Array, 'bytes');
    case 'bytes|document':
      return is(value instanceof Uint8Array || obj(value), 'bytes or a document');
    case 'object':
    case 'document':
      return is(obj(value), 'an object');
    case 'finding':
      return is(obj(value) && ['code', 'severity', 'rule', 'region', 'message'].every((k) => k in value), 'a finding');
    case 'any':
      return [];
    case 'baud':
      return is(value === 'default' || value === 'auto' || Number.isInteger(value), 'a baud');
    case 'action':
      return checkAction(value, where);
    default:
      if (base.startsWith('enum:')) return is(base.slice(5).split('|').includes(value as string), base);
      if (base.startsWith('$')) {
        const s = contract.shapes[base.slice(1)];
        return s ? checkKeys(value, s.keys, s.optional_keys ?? {}, where) : [`${where}: unknown shape ${base}`];
      }
      return [`${where}: unknown type ${type}`];
  }
}

export function checkKeys(value: unknown, keys: Record<string, string>, optionalKeys: Record<string, string>, where: string): string[] {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return [`${where}: not an object`];
  const v = value as Json;
  const errors: string[] = [];
  for (const k of Object.keys(keys)) if (!(k in v)) errors.push(`${where}: missing key ${k}`);
  for (const k of Object.keys(v)) if (!(k in keys) && !(k in optionalKeys)) errors.push(`${where}: undeclared key ${k}`);
  for (const [k, x] of Object.entries(v)) {
    const t = keys[k] ?? optionalKeys[k];
    if (t !== undefined) errors.push(...checkType(x, t, `${where}.${k}`));
  }
  return errors;
}

export function checkAction(value: unknown, where: string): string[] {
  if (typeof value !== 'object' || value === null) return [`${where}: not an action`];
  const { type, ...rest } = value as Json;
  const record = contract.actions.records[type as string];
  if (!record) return [`${where}: unknown action type ${String(type)}`];
  return checkKeys(rest, record.keys, {}, `${where} (${String(type)})`);
}

export function checkResult(value: unknown, result: Result, args: Record<string, unknown>, where: string): string[] {
  let r = result;
  while (r.by_arg !== undefined) r = (args[r.by_arg] ? r.true : r.false) as Result;
  if (r.open) return typeof value === 'object' && value !== null ? [] : [`${where}: not an object`];
  return checkType(value, r.type as string, where);
}
