// The package against the API contract spec/dictionary/binding_api.json (ADR 0015): every function is there with the
// arguments of the contract, its result has the keys of the contract, every error kind is the contract's, and the machine
// classes take the contract's options. The Python package is tested against the same file.
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { ERROR_KINDS, JaytError, runMachine } from '../../src/index.js';
import { MACHINE_OPTIONS, MACHINE_PATHS } from '../../src/generated/contract.js';
import {
  callFunction,
  camel,
  checkAction,
  checkResult,
  checkType,
  contract,
  exampleArgs,
  jsName,
  optional,
  required,
  resolve,
  sample,
} from '../support/contract.js';
import { FakeTransport, ScriptedMachine } from '../support/fakes.js';

const functions = Object.entries(contract.functions);
const exported = jayt as unknown as Record<string, unknown>;

function thrown(f: () => unknown): JaytError {
  try {
    f();
  } catch (e) {
    expect(e).toBeInstanceOf(JaytError);
    return e as JaytError;
  }
  throw new Error('did not throw');
}

describe('the functions of the contract', () => {
  it('are exactly the functions and classes the package exports (plus the error type, the list of kinds and the driver)', () => {
    const declared = new Set([
      ...functions.map(([n, f]) => jsName(n, f)),
      ...Object.keys(contract.machines.classes),
    ]);
    // `export` is the alias of `exportDocument`
    const extra = new Set(['export', 'JaytError', 'ERROR_KINDS', 'Machine', 'runMachine', 'MAX_STEPS', 'Recorder', 'sha256Hex']);
    expect(new Set(Object.keys(exported))).toEqual(new Set([...declared, ...extra]));
    expect(exported['export']).toBe(exported['exportDocument']);
  });

  it.each(functions)('%s takes the required arguments positionally and the optional ones as options', (name, f) => {
    const fn = exported[jsName(name, f)] as (...a: unknown[]) => unknown;
    expect(typeof fn).toBe('function');
    expect(fn.length).toBe(required(f).length + (optional(f).length > 0 ? 1 : 0));
  });

  it.each(functions)('%s returns the keys of the contract', (name, f) => {
    const args = exampleArgs(f);
    expect(checkResult(callFunction(name, args), f.result, args, name)).toEqual([]);
  });

  const withOption = functions.flatMap(([name, f]) => optional(f).map((a) => [name, a.name] as const));
  it.each(withOption)('%s accepts the option %s', (name, option) => {
    const f = contract.functions[name] as (typeof contract.functions)[string];
    const args = exampleArgs(f, option);
    expect(checkResult(callFunction(name, args), f.result, args, `${name}(${option})`)).toEqual([]);
  });

  it.each(functions.filter(([, f]) => optional(f).length > 0))('%s refuses an option the contract does not have', (name, f) => {
    const fn = exported[jsName(name, f)] as (...a: unknown[]) => unknown;
    const positional = required(f).map((a) => resolve(a.example));
    const e = thrown(() => fn(...positional, { noSuchOption: 1 }));
    expect(e.kind).toBe('request');
    expect(e.message).toMatch(/unknown option "noSuchOption"/);
    expect(thrown(() => fn(...positional, 5)).kind).toBe('request');
  });

  it('the result of dump depends on `decoded` as the contract says', () => {
    const f = contract.functions['dump'] as (typeof contract.functions)[string];
    const plain = callFunction('dump', exampleArgs(f)) as Record<string, unknown>;
    const decoded = callFunction('dump', exampleArgs(f, 'decoded')) as Record<string, unknown>;
    expect('hex' in plain).toBe(true);
    expect('hex' in (decoded as object)).toBe(false);
  });

  it('a build template is a file or a document, the same result', () => {
    const doc = sample('ft3185_document') as Parameters<typeof jayt.build>[0];
    const wire = sample('ft3185_wire') as Uint8Array;
    expect(jayt.build(doc, { template: doc }).data).toEqual(jayt.build(doc, { template: wire }).data);
    expect(jayt.build(doc, { template: wire }).data).toEqual(wire);
  });
});

describe('the error kinds of the contract', () => {
  const kinds = contract.error_kinds;

  it('are the kinds of the package, and each is documented on JaytError', () => {
    expect([...ERROR_KINDS]).toEqual(kinds.map((k) => k.name));
    const source = JaytError.toString();
    expect(source).toContain('JaytError');
    expect(new JaytError('parse', 'm', { offset: 4, region: 'r' })).toMatchObject({ kind: 'parse', message: 'm', offset: 4, region: 'r' });
  });

  it.each(kinds.filter((k) => k.reach === 'function'))('$name is reachable by its example', (k) => {
    const ex = k.example as { function: string; args: Record<string, unknown> };
    const e = thrown(() => callFunction(ex.function, resolve(ex.args) as Record<string, unknown>));
    expect(e.kind).toBe(k.name);
    if (k.name === 'parse') {
      expect(typeof e.offset).toBe('number');
      expect(typeof e.region).toBe('string');
    } else {
      expect([e.offset, e.region]).toEqual([undefined, undefined]);
    }
  });

  it('the functions list only declared kinds', () => {
    const names = new Set(kinds.map((k) => k.name));
    for (const [, f] of functions) for (const k of f.errors) expect(names.has(k)).toBe(true);
  });

  it('the kinds of the driver and the transports are raised there', async () => {
    await expect(runMachine(new ScriptedMachine([[]]), new FakeTransport())).rejects.toMatchObject({ kind: 'driver' });
    const write = new ScriptedMachine([[]], 'write');
    await expect(runMachine(write, new FakeTransport([], true))).rejects.toMatchObject({ kind: 'refused' });
    const { WebSerialTransport } = await import('../../src/transport/webserial.js');
    await expect(WebSerialTransport.open({} as never, jayt.linkSettings('ft3185'))).rejects.toMatchObject({ kind: 'transport' });
  });
});

describe('the machines of the contract', () => {
  const classes = Object.entries(contract.machines.classes);

  /** The example values of the required options of a class (the write machines' `target`). */
  const requiredOptions = (spec: (typeof classes)[number][1]): Record<string, unknown> =>
    Object.fromEntries(spec.options.filter((o) => !o.optional).map((o) => [camel(o.name), resolve(o.example)]));

  it.each(classes)('%s takes the options of the contract', (name, spec) => {
    const Cls = exported[name] as new (o?: Record<string, unknown>) => { radio: string; path: string };
    const base = requiredOptions(spec);
    const required = Object.keys(base).length > 0;
    const m = new Cls(required ? base : undefined);
    expect([m.radio, m.path]).toEqual([spec.radio, spec.path]);
    if (required) {
      // the options object and its required option cannot be left out
      expect(thrown(() => new Cls()).kind).toBe('request');
      expect(thrown(() => new Cls({})).kind).toBe('request');
    }
    const every: Record<string, unknown> = {};
    for (const o of spec.options.filter((x) => x.optional)) {
      const value = resolve(o.example);
      every[camel(o.name)] = value;
      expect(new Cls({ ...base, [camel(o.name)]: value }).radio).toBe(spec.radio);
      expect(new Cls({ ...base, [camel(o.name)]: o.default ?? undefined }).radio).toBe(spec.radio);
    }
    if (spec.options.length > 0) {
      expect(new Cls({ ...base, ...every }).radio).toBe(spec.radio);
      expect(thrown(() => new Cls({ ...base, noSuchOption: 1 })).kind).toBe('request');
    }
  });

  it("the paths of the classes are the contract's, and the generated tables say the same", () => {
    expect(
      classes
        .filter(([, spec]) => spec.path === 'write')
        .map(([n]) => n)
        .sort(),
    ).toEqual(['Ft3185Write', 'Ftx1Write']);
    expect(MACHINE_PATHS).toEqual(Object.fromEntries(classes.map(([n, spec]) => [n, spec.path])));
    expect(MACHINE_OPTIONS['Ftx1Write']).toEqual(
      contract.machines.classes['Ftx1Write']?.options.map((o) => camel(o.name)),
    );
  });

  it.each(classes)('%s has the members of the contract', (name, spec) => {
    const Cls = exported[name] as new (o?: Record<string, unknown>) => Record<string, unknown>;
    const base = requiredOptions(spec);
    const m = new Cls(Object.keys(base).length > 0 ? base : undefined);
    const { members } = contract.machines;
    for (const p of members.properties) expect(checkType(m[camel(p.name)], p.type, p.name)).toEqual([]);
    for (const method of members.methods) {
      const fn = m[camel(method.name)] as (...a: unknown[]) => unknown;
      const out = fn.call(m, ...method.args.map((a) => (a.type === 'number' ? 1.5 : new Uint8Array(0))));
      expect(checkType(out, members.returns, method.name)).toEqual([]);
    }
  });

  it('an action is one of the records of the contract', () => {
    const m = new jayt.Ftx1Identify();
    const actions = [...m.start(), ...m.tick(60), ...m.disconnected()];
    for (const a of actions) expect(checkAction(a, 'action')).toEqual([]);
    expect(new Set(actions.map((a) => a.type))).toEqual(new Set(['set_baud', 'wait', 'send', 'failed']));
    expect(Object.keys(contract.actions.records).sort()).toEqual(
      ['done', 'failed', 'progress', 'save_backup', 'send', 'set_baud', 'wait'],
    );
  });

  it('cat and p105 are options of the read and default to the opt-ins', () => {
    for (const o of [{ p105: true }, { cat: true }, { cat: false, optIns: ['cat_settings'] }]) {
      expect(new jayt.Ftx1Read({ plan: 'none', ...o }).path).toBe('read');
    }
  });
});

describe('classifyPorts', () => {
  it('classifies described ports from the spec, purely', () => {
    const out = jayt.classifyPorts([
      { name: '/dev/cu.A', kind: 'usb', vid: 0x10c4, pid: 0xea70, interface: 0 },
      { name: '/dev/cu.B', kind: 'usb', vid: 0x10c4, pid: 0xea70, interface: 1 },
      { name: '/dev/cu.C' },
    ]);
    expect(out.map((p) => [p.name, p.class, p.offered])).toEqual([
      ['/dev/cu.A', 'candidate', true],
      ['/dev/cu.B', 'not_programming', false],
      ['/dev/cu.C', 'other', false],
    ]);
    expect(out[0]?.radios).toEqual(['ftx1']);
    expect(thrown(() => jayt.classifyPorts({} as never)).kind).toBe('request');
    expect(thrown(() => jayt.classifyPorts([{ vid: 1 }] as never)).kind).toBe('request');
  });
});
