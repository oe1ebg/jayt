// Unit tier: the logic behind the Radio tab that the component only shows: the read opt-ins offered (from the spec), the
// identify line and details, the options of a read down to the request the platform receives, and saving a recording.
// A fake platform; nothing here talks to a radio.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import type { Platform, ReadCapture, ReadRequest } from '../../src/platform.js';
import {
  READ_PLANS,
  describeIdentity,
  exKeyChoices,
  filterExKeys,
  identifyRadio,
  identityLine,
  readFromRadio,
  readOptIns,
  readPlanInfo,
  saveCapture,
} from '../../src/radio.js';
import { fakePlatform } from '../support/samples.js';

const protocol = JSON.parse(
  readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '../../../../spec/dictionary/protocol_ftx1.json'), 'utf-8'),
) as {
  read_allowlist: { opt_in?: string; label: string; doc: string }[];
  opt_ins: { key: string }[];
};

const details = { id: '0840', model: 'AH084M', variant: 'optima', ve: { '0': '0110', '1': '0110', '5': null } };

describe('the read opt-ins offered', () => {
  it('are the opt-ins the read allowlist names, with the label and text of the entries (from the spec)', () => {
    const want = protocol.read_allowlist
      .filter((e) => e.opt_in !== undefined)
      .map((e) => ({ key: e.opt_in, label: e.label, doc: e.doc }));
    expect(want.map((o) => o.key)).toEqual(['cat_settings', 'p105']);
    expect(readOptIns('ftx1')).toEqual(want);
  });

  it('leave out the opt-ins of the write path, and the FT-3185 has none', () => {
    const keys = readOptIns('ftx1').map((o) => o.key);
    const all = protocol.opt_ins.map((o) => o.key);
    expect(all).toEqual(expect.arrayContaining(['link_change', 'rt_extra']));
    expect(keys).not.toContain('link_change');
    expect(keys).not.toContain('rt_extra');
    expect(readOptIns('ft3185')).toEqual([]);
  });

  it('hands out copies, so a caller cannot change what the next one gets', () => {
    readOptIns('ftx1')[0]!.key = 'changed';
    expect(readOptIns('ftx1')[0]!.key).toBe('cat_settings');
  });
});

describe('the identity of an FTX-1', () => {
  it('is worded like the command-line tool: model, variant name, firmware in the form of the spec, port', () => {
    expect(identityLine(details, '/dev/cu.x')).toBe('FTX-1 (Optima) — firmware V01-10 — /dev/cu.x');
    expect(identityLine(details)).toBe('FTX-1 (Optima) — firmware V01-10');
    expect(identityLine({ id: '0840', variant: 'field', ve: { '0': null } }, 'P')).toBe('FTX-1 (Field) — P');
    expect(identityLine({ id: '0840', variant: 'something_new' })).toBe('FTX-1 (variant unknown)');
  });

  it('is the line the host made when it made one, and nothing without an ID answer', () => {
    expect(identityLine({ ...details, display: 'FTX-1 (Optima) — firmware V01-10 — PORT' }, 'ignored')).toBe(
      'FTX-1 (Optima) — firmware V01-10 — PORT',
    );
    expect(identityLine({ variant: 'optima' })).toBeNull();
    expect(identityLine({ display: '' })).toBeNull();
  });

  it('lists the key details', () => {
    expect(describeIdentity(details, 'P')).toEqual({
      line: 'FTX-1 (Optima) — firmware V01-10 — P',
      rows: [
        ['ID answer', '0840'],
        ['Model code', 'AH084M'],
        ['Variant', 'Optima'],
        ['Firmware', 'V01-10'],
        ['Firmware units', 'VE0 0110, VE1 0110, VE5 -'],
      ],
    });
    expect(describeIdentity({})).toBeNull();
  });
});

function radioPlatform(identify: () => Promise<Record<string, unknown>>, requests: ReadRequest[] = [], capture?: ReadCapture): Platform {
  return {
    ...fakePlatform(),
    radio: {
      async listPorts() {
        return [];
      },
      identify,
      async read(request, _onProgress, onCapture) {
        requests.push(request);
        if (request.capture && onCapture && capture) onCapture(capture);
        return { image: new Uint8Array([1]), details: {} };
      },
    },
  };
}

describe('identify', () => {
  it('shows the line and details, or the error text like a read error', async () => {
    const ok = await identifyRadio(radioPlatform(async () => details), 'P', 'ftx1');
    expect(ok).toMatchObject({ ok: true, value: { line: 'FTX-1 (Optima) — firmware V01-10 — P' } });
    expect(await identifyRadio(radioPlatform(() => Promise.reject(new Error('identify aborted (timeout)'))), 'P', 'ftx1')).toEqual({
      ok: false,
      error: 'identify aborted (timeout)',
    });
    const silent = await identifyRadio(radioPlatform(async () => ({ ve: {} })), 'P', 'ftx1');
    expect(silent.ok).toBe(false);
  });

  it('is for the FTX-1 and for a host with a radio only', async () => {
    let called = 0;
    const p = radioPlatform(async () => {
      called += 1;
      return details;
    });
    expect((await identifyRadio(p, 'P', 'ft3185')).ok).toBe(false);
    expect((await identifyRadio(fakePlatform(), 'P', 'ftx1')).ok).toBe(false);
    expect(called).toBe(0);
  });
});

describe('the request a read sends to the platform', () => {
  it('names nothing by default: no opt-in, no capture', async () => {
    const requests: ReadRequest[] = [];
    await readFromRadio(radioPlatform(async () => ({}), requests), 'P', 'ftx1');
    await readFromRadio(radioPlatform(async () => ({}), requests), 'P', 'ftx1', undefined, { optIns: [], capture: false });
    expect(requests).toEqual([
      { port: 'P', radio: 'ftx1' },
      { port: 'P', radio: 'ftx1' },
    ]);
  });

  it('carries the ticked opt-ins by key, unchanged (an unknown key is the core\'s to refuse), and the wish for a recording', async () => {
    const requests: ReadRequest[] = [];
    const p = radioPlatform(async () => ({}), requests);
    await readFromRadio(p, 'P', 'ftx1', undefined, { baud: 'auto', optIns: ['p105', 'cat_settings'], capture: true });
    await readFromRadio(p, 'P', 'ftx1', undefined, { optIns: ['link_change'] });
    expect(requests).toEqual([
      { port: 'P', radio: 'ftx1', baud: 'auto', optIns: ['p105', 'cat_settings'], capture: true },
      { port: 'P', radio: 'ftx1', optIns: ['link_change'] },
    ]);
    // never as flags of their own
    expect(requests.some((r) => 'cat' in r || 'p105' in r)).toBe(false);
  });

  it('passes the recording on to the caller', async () => {
    const got: ReadCapture[] = [];
    const rec: ReadCapture = { kind: 'document', name: 'ftx1-read-capture.json', text: '{}' };
    await readFromRadio(radioPlatform(async () => ({}), [], rec), 'P', 'ftx1', undefined, { capture: true, onCapture: (c) => got.push(c) });
    expect(got).toEqual([rec]);
  });
});

describe('the EX keys offered', () => {
  const choices = [
    { key: '01-01-01', name: 'Dimmer' },
    { key: '01-02-03', name: 'Key Beep Level' },
    { key: '04-02-05', name: 'Squelch' },
  ];

  it('are the generated list for the FTX-1 (key and name, each given) and none for the FT-3185', () => {
    const ftx1 = exKeyChoices('ftx1');
    expect(ftx1.length).toBeGreaterThan(0);
    for (const c of ftx1) {
      expect(c.key).toMatch(/^\d\d-\d\d-\d\d$/);
      expect(c.name).not.toBe('');
    }
    expect(exKeyChoices('ft3185')).toEqual([]);
    expect(exKeyChoices('other')).toEqual([]);
  });

  it('hands out copies', () => {
    exKeyChoices('ftx1')[0]!.key = 'changed';
    expect(exKeyChoices('ftx1')[0]!.key).not.toBe('changed');
  });

  it('are all kept by an empty or blank filter', () => {
    expect(filterExKeys(choices, '')).toEqual(choices);
    expect(filterExKeys(choices, '   ')).toEqual(choices);
  });

  it('are filtered by key, by name and in any case', () => {
    expect(filterExKeys(choices, '04-02')).toEqual([choices[2]]);
    expect(filterExKeys(choices, 'beep')).toEqual([choices[1]]);
    expect(filterExKeys(choices, 'KEY BEEP')).toEqual([choices[1]]);
    expect(filterExKeys(choices, 'dIMmer')).toEqual([choices[0]]);
    expect(filterExKeys(choices, '01-0')).toEqual([choices[0], choices[1]]);
  });

  it('are none when nothing matches', () => {
    expect(filterExKeys(choices, 'no such key')).toEqual([]);
  });
});

describe('the read plans', () => {
  it('are rt, adms and none, with their labels and meanings', () => {
    expect(READ_PLANS.map((p) => [p.id, p.label, p.meaning])).toEqual([
      ['rt', 'Whole image (RT)', 'whole image (126 blocks of 1024 bytes)'],
      ['adms', 'ADMS channels', 'channel memory areas only (102 requests over MEM-CH, MEM-CH INFO and HOME)'],
      ['none', 'No image', 'no image, only the chosen extras'],
    ]);
    for (const p of READ_PLANS) expect(readPlanInfo(p.id)).toEqual(p);
  });
});

describe('saving a recording', () => {
  it('offers the text of a document for saving as JSON, and reports a place the host already saved to', async () => {
    const p = fakePlatform();
    expect(await saveCapture(p, { kind: 'document', name: 'x.json', text: '{"a":1}' })).toBe(true);
    expect(p.saved).toEqual([{ name: 'x.json', data: '{"a":1}', mime: 'application/json' }]);
    expect(await saveCapture(p, { kind: 'saved', path: '/tmp/x.json' })).toBe(true);
    expect(await saveCapture(p, { kind: 'saved', path: null })).toBe(false);
    expect(p.saved).toHaveLength(1);
  });
});
