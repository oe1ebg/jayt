// Turns the API contract (spec/dictionary/binding_api.json) into TypeScript: the result shapes of the functions, the action
// records of the machines, the option objects, the error kinds and the tables of option names the wrappers check their
// arguments against. Used by gen-types.mjs; the output (src/generated/contract.ts) is build output and is not committed.

const camel = (s) => s.replace(/_([a-z0-9])/g, (_, c) => c.toUpperCase());
const pascal = (s) => {
  const c = camel(s);
  return c[0].toUpperCase() + c.slice(1);
};

const BASES = {
  string: 'string',
  int: 'number',
  number: 'number',
  bool: 'boolean',
  bytes: 'Uint8Array',
  'bytes|document': 'Uint8Array | RadioDocument',
  any: 'unknown',
  object: 'Record<string, unknown>',
  document: 'RadioDocument',
  finding: 'Finding',
  action: 'Action',
  baud: 'Baud',
};

/** A type string of the contract (`string?`, `$Shape[]`, `enum:a|b`, ...) as a TypeScript type. */
export function tsType(type) {
  const m = /^(bytes\|document|[^[?]+)(\[\])?(\?)?$/.exec(type);
  if (!m) throw new Error(`bad contract type ${JSON.stringify(type)}`);
  const [, base, list, nullable] = m;
  let t;
  if (base in BASES) t = BASES[base];
  else if (base.startsWith('$')) t = base.slice(1);
  else if (base.startsWith('enum:')) t = base.slice(5).split('|').map((v) => `'${v}'`).join(' | ');
  else throw new Error(`unknown contract type ${JSON.stringify(type)}`);
  if (list) t = t.includes(' ') ? `(${t})[]` : `${t}[]`;
  return nullable ? `${t} | null` : t;
}

const doc = (text, indent = '') =>
  `${indent}/** ${text.replace(/\*\//g, '* /')} */\n`;

function shape(name, s) {
  let out = doc(s.doc) + `export interface ${name} {\n`;
  for (const [k, t] of Object.entries(s.keys)) out += `  ${k}: ${tsType(t)};\n`;
  for (const [k, t] of Object.entries(s.optional_keys ?? {})) out += `  ${k}?: ${tsType(t)};\n`;
  return out + '}\n';
}

function options(name, text, args) {
  let out = doc(text) + `export interface ${name} {\n`;
  for (const a of args) {
    if (a.doc) out += doc(a.doc, '  ');
    out += `  ${camel(a.name)}${a.optional ? '?' : ''}: ${tsType(a.type)};\n`;
  }
  return out + '}\n';
}

export function contractToTs(c) {
  let out = `import type { Finding } from './findings.js';\nimport type { Ft3185Document, Ftx1Document } from './radio.js';\n\n`;
  out += `/** A radio document (spec/schema/radio.schema.json): the one a file exports to and a build starts from. */\n`;
  out += `export type RadioDocument = Ftx1Document | Ft3185Document;\n\n`;
  out += doc('The serial rate a sequence starts with: the radio\'s default, the baud search of the sequence, or one rate it offers.');
  out += `export type Baud = 'default' | 'auto' | number;\n\n`;

  const kinds = c.error_kinds.map((k) => k.name);
  out += doc('Every kind a JaytError can have (error_kinds of the contract).');
  out += `export const ERROR_KINDS = [${kinds.map((k) => `'${k}'`).join(', ')}] as const;\n`;
  out += `export type JaytErrorKind = (typeof ERROR_KINDS)[number];\n\n`;

  for (const [name, s] of Object.entries(c.shapes)) out += shape(name, s) + '\n';

  const actions = [];
  for (const [type, r] of Object.entries(c.actions.records)) {
    const name = `${pascal(type)}Action`;
    actions.push(name);
    let body = doc(r.doc) + `export interface ${name} {\n  type: '${type}';\n`;
    for (const [k, t] of Object.entries(r.keys)) body += `  ${k}: ${tsType(t)};\n`;
    out += body + '}\n\n';
  }
  out += doc(c.actions.doc);
  out += `export type Action =\n${actions.map((a) => `  | ${a}`).join('\n')};\n\n`;

  const table = {};
  for (const [name, f] of Object.entries(c.functions)) {
    const js = f.js_name ?? camel(name);
    const optional = f.args.filter((a) => a.optional);
    table[js] = optional.map((a) => camel(a.name));
    if (optional.length > 0) out += options(`${pascal(js)}Options`, `Options of ${js}: ${f.doc}`, optional) + '\n';
  }
  out += doc('The names of the optional arguments of each function (its options object).');
  out += `export const FUNCTION_OPTIONS: Readonly<Record<string, readonly string[]>> = ${JSON.stringify(table)};\n\n`;

  const machines = {};
  const paths = {};
  for (const [name, m] of Object.entries(c.machines.classes)) {
    machines[name] = m.options.map((o) => camel(o.name));
    paths[name] = m.path;
    out += options(`${name}Options`, m.doc, m.options) + '\n';
  }
  out += doc('The names of the options of each machine class.');
  out += `export const MACHINE_OPTIONS: Readonly<Record<string, readonly string[]>> = ${JSON.stringify(machines)};\n\n`;
  out += doc('The gate path of each machine class: the machines of the write path are the only ones that can write to a radio.');
  out += `export const MACHINE_PATHS: Readonly<Record<string, 'read' | 'write'>> = ${JSON.stringify(paths)};\n`;
  return out;
}
