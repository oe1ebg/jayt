// A small validator for the subset of JSON Schema (draft 2020-12) that spec/schema/ uses for the output schemas:
// type, enum, const, required, properties, additionalProperties, items, minimum, maximum, anyOf, oneOf, allOf and $ref
// (to `#/...` and to the other files of spec/schema/ by relative name). Test code only: the package takes no validator
// as a dependency. An unknown keyword is an error, so a schema that grows past this subset fails loudly instead of
// being validated too leniently.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const schemaDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../../spec/schema');

type Schema = { [key: string]: unknown };

const ANNOTATIONS = new Set(['$schema', '$id', '$defs', 'title', 'description', 'doc', 'default', 'examples']);
const KNOWN = new Set([
  ...ANNOTATIONS,
  '$ref',
  'type',
  'enum',
  'const',
  'required',
  'properties',
  'additionalProperties',
  'items',
  'minimum',
  'maximum',
  'pattern',
  'anyOf',
  'oneOf',
  'allOf',
]);

const cache = new Map<string, Schema>();

/** A schema file of spec/schema/ by file name (`detect.schema.json`). */
export function loadSchema(file: string): Schema {
  let s = cache.get(file);
  if (s === undefined) {
    s = JSON.parse(readFileSync(path.join(schemaDir, file), 'utf-8')) as Schema;
    cache.set(file, s);
  }
  return s;
}

function pointer(root: Schema, fragment: string): Schema {
  let node: unknown = root;
  for (const part of fragment.split('/').filter((p) => p !== '')) {
    node = (node as Schema)[part.replace(/~1/g, '/').replace(/~0/g, '~')];
    if (node === undefined) throw new Error(`unresolved pointer #${fragment}`);
  }
  return node as Schema;
}

function typeOf(v: unknown): string {
  if (v === null) return 'null';
  if (Array.isArray(v)) return 'array';
  if (typeof v === 'number') return Number.isInteger(v) ? 'integer' : 'number';
  return typeof v;
}

function typeMatches(want: string, v: unknown): boolean {
  const got = typeOf(v);
  return want === got || (want === 'number' && got === 'integer');
}

/** The errors of `value` against `schema` (found in `file`); an empty list means it is valid. */
export function validate(value: unknown, schema: Schema, file: string, at = '$'): string[] {
  for (const k of Object.keys(schema)) if (!KNOWN.has(k)) throw new Error(`${file}: keyword ${k} is not supported by the test validator`);
  if (typeof schema['$ref'] === 'string') {
    const [name, fragment = ''] = schema['$ref'].split('#');
    const target = name === undefined || name === '' ? file : name;
    const resolved = pointer(loadSchema(target), fragment);
    const errors = validate(value, resolved, target, at);
    if (errors.length > 0) return errors;
  }
  const errors: string[] = [];
  if ('const' in schema && JSON.stringify(schema['const']) !== JSON.stringify(value)) errors.push(`${at}: not the constant ${JSON.stringify(schema['const'])}`);
  if (Array.isArray(schema['enum']) && !schema['enum'].some((e) => JSON.stringify(e) === JSON.stringify(value))) errors.push(`${at}: not one of ${JSON.stringify(schema['enum'])}`);
  if (schema['type'] !== undefined) {
    const types = Array.isArray(schema['type']) ? (schema['type'] as string[]) : [schema['type'] as string];
    if (!types.some((t) => typeMatches(t, value))) errors.push(`${at}: is ${typeOf(value)}, not ${types.join(' or ')}`);
  }
  if (typeof value === 'string' && typeof schema['pattern'] === 'string' && !new RegExp(schema['pattern']).test(value)) {
    errors.push(`${at}: does not match ${schema['pattern']}`);
  }
  if (typeof value === 'number') {
    if (typeof schema['minimum'] === 'number' && value < schema['minimum']) errors.push(`${at}: below ${schema['minimum']}`);
    if (typeof schema['maximum'] === 'number' && value > schema['maximum']) errors.push(`${at}: above ${schema['maximum']}`);
  }
  if (Array.isArray(value) && schema['items'] !== undefined) {
    value.forEach((item, i) => errors.push(...validate(item, schema['items'] as Schema, file, `${at}[${i}]`)));
  }
  if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
    const obj = value as Record<string, unknown>;
    const props = (schema['properties'] ?? {}) as Record<string, Schema>;
    for (const key of (schema['required'] ?? []) as string[]) if (!(key in obj)) errors.push(`${at}: missing required key ${key}`);
    for (const [key, v] of Object.entries(obj)) {
      if (key in props) errors.push(...validate(v, props[key]!, file, `${at}.${key}`));
      else if (schema['additionalProperties'] === false) errors.push(`${at}: unexpected key ${key}`);
      else if (typeof schema['additionalProperties'] === 'object') errors.push(...validate(v, schema['additionalProperties'] as Schema, file, `${at}.${key}`));
    }
  }
  if (Array.isArray(schema['allOf'])) for (const s of schema['allOf'] as Schema[]) errors.push(...validate(value, s, file, at));
  if (Array.isArray(schema['anyOf'])) {
    const branches = (schema['anyOf'] as Schema[]).map((s) => validate(value, s, file, at));
    if (!branches.some((b) => b.length === 0)) errors.push(`${at}: matches none of the alternatives: ${branches.map((b) => b[0]).join(' | ')}`);
  }
  if (Array.isArray(schema['oneOf'])) {
    const branches = (schema['oneOf'] as Schema[]).map((s) => validate(value, s, file, at));
    const hits = branches.filter((b) => b.length === 0).length;
    if (hits !== 1) errors.push(`${at}: matches ${hits} of the alternatives, not one: ${branches.map((b) => b[0]).join(' | ')}`);
  }
  return errors;
}

/** A copy of an object without one key: the negative cases of the tests. */
export function without(value: object, key: string): Record<string, unknown> {
  return Object.fromEntries(Object.entries(value).filter(([k]) => k !== key));
}

/** The errors of `value` against a whole schema file of spec/schema/, or against one of its named `$defs`. */
export function validateFile(value: unknown, file: string, def?: string): string[] {
  const schema = loadSchema(file);
  return validate(value, def === undefined ? schema : pointer(schema, `/$defs/${def}`), file);
}
