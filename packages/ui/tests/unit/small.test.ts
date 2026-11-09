// Unit tests of the small pure modules: store, doc helpers, formatting, findings, diff view, file names.
import { describe, expect, it, vi } from 'vitest';
import type { CheckReport, DiffReport, RadioDocument } from 'jayt';
import { getPath, hasUnknownHex, isRecord, otherRadio, radioOf, sourceFormat, withoutUnknownHex } from '../../src/doc.js';
import { describeDiff } from '../../src/diffView.js';
import { attempt, describeError } from '../../src/errors.js';
import { bytesLookLikeText, convertedName, documentName, editedName, extensionOf, stemOf } from '../../src/fileNames.js';
import { summarize, whereOf } from '../../src/findings.js';
import { formatBytes, formatHz, hex, hexByte, plural, shortValue } from '../../src/format.js';
import { writable } from '../../src/store.js';
import { detect } from 'jayt';

const doc = (o: Record<string, unknown>) => o as unknown as RadioDocument;

describe('store', () => {
  it('calls subscribers at once and on change, not on an equal value', () => {
    const s = writable(1);
    const seen: number[] = [];
    const off = s.subscribe((v) => seen.push(v));
    s.set(2);
    s.set(2);
    s.update((v) => v + 1);
    off();
    s.set(9);
    expect(seen).toEqual([1, 2, 3]);
    expect(s.get()).toBe(9);
  });

  it('survives a subscriber that unsubscribes while being called', () => {
    const s = writable(0);
    const spy = vi.fn();
    const off = s.subscribe(() => {
      spy();
    });
    s.subscribe(() => off());
    s.set(1);
    expect(spy).toHaveBeenCalled();
  });
});

describe('doc helpers', () => {
  it('reads dotted paths through objects and arrays', () => {
    const d = { a: { b: [{ c: 5 }] } };
    expect(getPath(d, 'a.b.0.c')).toBe(5);
    expect(getPath(d, 'a.x.y')).toBeUndefined();
    expect(getPath(d, 'a.b.z')).toBeUndefined();
    expect(getPath(d, '')).toBe(d);
    expect(getPath(5, 'a')).toBeUndefined();
    expect(isRecord([])).toBe(false);
  });

  it('knows the radio, the other radio and the source format', () => {
    expect(radioOf(doc({ radio: 'FTX-1' }))).toBe('FTX-1');
    expect(() => radioOf(doc({ radio: 'X' }))).toThrow(/unknown radio/);
    expect(otherRadio('FTX-1')).toBe('FT-3185');
    expect(otherRadio('FT-3185')).toBe('FTX-1');
    expect(sourceFormat(doc({ source: { format: 'ftx1_rt' } }))).toBe('ftx1_rt');
    expect(sourceFormat(doc({}))).toBeUndefined();
  });

  it('drops unknown_hex without changing the original', () => {
    const d = doc({ radio: 'FTX-1', unknown_hex: [1] });
    expect(hasUnknownHex(d)).toBe(true);
    const stripped = withoutUnknownHex(d);
    expect(hasUnknownHex(stripped)).toBe(false);
    expect(hasUnknownHex(d)).toBe(true);
  });
});

describe('format', () => {
  it('formats frequencies', () => {
    expect(formatHz(145500000)).toBe('145.500 MHz');
    expect(formatHz(7100000)).toBe('7.100 MHz');
    expect(formatHz(433512500)).toBe('433.5125 MHz');
    expect(formatHz(0)).toBe('0');
    expect(formatHz(Number.NaN)).toBe('NaN');
  });

  it('formats numbers and values', () => {
    expect(hex(255)).toBe('0x0000FF');
    expect(hexByte(10)).toBe('0A');
    expect(formatBytes(10)).toBe('10 bytes');
    expect(formatBytes(2048)).toBe('2.0 KiB');
    expect(formatBytes(3 * 1024 * 1024)).toBe('3.00 MiB');
    expect(shortValue(undefined)).toBe('(absent)');
    expect(shortValue('x')).toBe('"x"');
    expect(shortValue('x'.repeat(100), 10)).toHaveLength(10);
    expect(plural(1, 'error')).toBe('1 error');
    expect(plural(2, 'error')).toBe('2 errors');
  });
});

describe('findings', () => {
  const report = (findings: CheckReport['findings']): CheckReport => ({ findings, format: 'ftx1_image', notes: [], ok: findings.every((f) => f.severity !== 'error') });
  const f = (severity: 'error' | 'warning', code: string, extra: object = {}) => ({ code, severity, rule: 'r', offset: null, region: '', message: code, ...extra });

  it('puts errors first, keeps the core order within a severity', () => {
    const s = summarize(report([f('warning', 'W1'), f('error', 'E1'), f('warning', 'W2'), f('error', 'E2')]));
    expect(s.items.map((i) => i.code)).toEqual(['E1', 'E2', 'W1', 'W2']);
    expect(s.headline).toBe('2 errors, 2 warnings');
    expect(s.level).toBe('error');
  });

  it('says so when there are no findings or no report', () => {
    expect(summarize(report([])).headline).toBe('no findings');
    expect(summarize(report([])).level).toBe('ok');
    expect(summarize(null).items).toEqual([]);
    expect(summarize(report([f('warning', 'W')])).level).toBe('warning');
  });

  it('says where a finding is', () => {
    expect(whereOf(f('error', 'E', { path: 'channels.0.freq_hz' }) as never)).toBe('channels.0.freq_hz');
    expect(whereOf(f('error', 'E', { region: 'ftx1_image.home', offset: 255 }) as never)).toBe('ftx1_image.home · offset 0xFF');
  });
});

describe('diff view', () => {
  it('describes an identical and a differing report', () => {
    expect(describeDiff(null).headline).toBe('');
    const same: DiffReport = { radio: 'FTX-1', named: [], ranges: [], bytes_skipped: null, differs: false };
    expect(describeDiff(same).headline).toMatch(/identical/);
    const diff: DiffReport = {
      radio: 'FTX-1',
      named: [{ path: 'channels.0.name', old: 'A', new: 'B' }],
      ranges: [{ offset: 16, length: 4, region: 'x.y' }],
      bytes_skipped: 'because',
      differs: true,
    };
    const v = describeDiff(diff);
    expect(v.headline).toBe('1 value differ; 1 byte range not explained by a value');
    expect(v.named[0]).toEqual({ path: 'channels.0.name', old: '"A"', new: '"B"' });
    expect(v.ranges[0]).toEqual({ offset: '0x000010', length: 4, region: 'x.y' });
    expect(v.skipped).toBe('because');
  });
});

describe('file names', () => {
  it('derives suggested names', () => {
    expect(stemOf('/a/b/radio.FTX1')).toBe('radio');
    expect(stemOf('noext')).toBe('noext');
    expect(stemOf('.hidden')).toBe('.hidden');
    expect(extensionOf('C:\\x\\radio.bin')).toBe('.bin');
    expect(extensionOf('noext')).toBe('');
    expect(documentName('radio.bin', 'json')).toBe('radio.json');
    expect(documentName('radio.bin', 'yaml')).toBe('radio.yaml');
    expect(editedName('radio.FTX1')).toBe('radio.edited.FTX1');
    expect(convertedName('radio.bin', 'FT-3185', '.json')).toBe('radio.ft-3185.json');
  });

  it('tells text from binary', () => {
    expect(bytesLookLikeText(new TextEncoder().encode('radio: FTX-1\n'))).toBe(true);
    expect(bytesLookLikeText(new Uint8Array([1, 2, 3]))).toBe(false);
    expect(bytesLookLikeText(new Uint8Array())).toBe(false);
  });
});

describe('errors', () => {
  it('turns a throw into an outcome with the kind of a JaytError', () => {
    const bad = attempt(() => detect(new Uint8Array(3)));
    expect(bad.ok).toBe(false);
    if (!bad.ok) expect(bad.kind).toBe('unknown_format');
    const plain = attempt(() => {
      throw new Error('boom');
    });
    expect(plain).toEqual({ ok: false, error: 'boom' });
    expect(describeError('text')).toBe('text');
    expect(attempt(() => 1)).toEqual({ ok: true, value: 1 });
  });
});
