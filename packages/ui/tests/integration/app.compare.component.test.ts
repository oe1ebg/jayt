// @vitest-environment jsdom
// Integration tier, component flows over conformance/ files: diff (Compare tab) and convert (Convert tab). The whole App is
// mounted over the fake platform of tests/support and driven through roles, names and visible text. No radio, no port.
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { documentFromYaml } from 'jayt';
import { afterEach, describe, expect, it } from 'vitest';
import { asRec } from '../../src/doc.js';
import { describeDiff } from '../../src/diffView.js';
import { createSession } from '../../src/session.js';
import { regionsFor } from '../../src/settingsForm.js';
import { readBytes } from '../support/conformance.js';
import { fakePlatform } from '../support/samples.js';
import type { FakePlatform } from '../support/samples.js';
import { mountApp, textOf } from './componentHarness.js';

afterEach(() => cleanup());

const FTX1 = 'synthetic_ftx1_image_basic.bin';
const FT3185 = 'synthetic_ft3185_image_basic.bin';
const FT3185_VALUES = 'synthetic_ft3185_image_values.bin';

const tab = (name: string): HTMLElement => within(screen.getByRole('navigation', { name: 'Views' })).getByRole('button', { name });
const main = () => within(screen.getByRole('main'));

/** Mount the App with a file already open (the open flow itself is covered in app.files.component.test.ts). */
async function openIn(name: string, p: FakePlatform = fakePlatform()) {
  const session = createSession();
  expect(session.open(name, readBytes('files', name))).toBe(true);
  mountApp(p, session);
  await screen.findByRole('navigation', { name: 'Views' });
  return { p, session };
}

describe('diff', () => {
  it('asks for a second file first, and compares the edit button only when there is an edit', async () => {
    await openIn(FT3185);
    await fireEvent.click(tab('Compare'));
    await screen.findByRole('heading', { name: 'Compare' });
    expect(screen.getByText(/Pick a second file to compare with/)).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Compare with the file built from my edits' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('compares with a second file and lists the values that differ', async () => {
    const { p, session } = await openIn(FT3185);
    await fireEvent.click(tab('Compare'));
    p.next.push({ name: FT3185_VALUES, bytes: readBytes('files', FT3185_VALUES) });
    await fireEvent.click(screen.getByRole('button', { name: 'Compare with another file…' }));
    await screen.findByRole('heading', { name: `${FT3185} ↔ ${FT3185_VALUES}` });

    const report = session.state.diff!;
    expect(report.differs).toBe(true);
    const view = describeDiff(report);
    expect(screen.getByText(view.headline)).toBeTruthy();
    if (view.named.length > 0) {
      expect(screen.getByRole('heading', { name: 'Values that differ' })).toBeTruthy();
      for (const row of view.named.slice(0, 5)) expect(screen.getAllByText(row.path).length).toBeGreaterThan(0);
    }
    if (view.ranges.length > 0) expect(screen.getByRole('heading', { name: 'Byte ranges no value explains' })).toBeTruthy();
    expect(view.named.length + view.ranges.length).toBeGreaterThan(0);
  });

  it('says so when the two files are identical', async () => {
    const { p } = await openIn(FT3185);
    await fireEvent.click(tab('Compare'));
    p.next.push({ name: 'copy.bin', bytes: readBytes('files', FT3185) });
    await fireEvent.click(screen.getByRole('button', { name: 'Compare with another file…' }));
    expect(await screen.findByText('The two files are identical in every value and byte.')).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Values that differ' })).toBeNull();
  });

  it('refuses a second file that is no codeplug and shows the error', async () => {
    const { p, session } = await openIn(FT3185);
    await fireEvent.click(tab('Compare'));
    p.next.push({ name: 'junk.bin', bytes: new Uint8Array([9, 9, 9]) });
    await fireEvent.click(screen.getByRole('button', { name: 'Compare with another file…' }));
    const alert = await screen.findByRole('alert');
    expect(textOf(alert)).toContain('junk.bin');
    expect(session.state.diff).toBeNull();
  });

  it('compares the opened file with the file built from the edits, and the edited value is in the report', async () => {
    const { session } = await openIn(FTX1);
    expect(session.setChannel('channels', 0, { name: 'ALPH2' })).toBe(true);
    await fireEvent.click(tab('Compare'));
    const button = (await screen.findByRole('button', { name: 'Compare with the file built from my edits' })) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    await fireEvent.click(button);
    await screen.findByRole('heading', { name: `${FTX1} ↔ built from the edited document` });
    const report = session.state.diff!;
    expect(report.differs).toBe(true);
    expect(report.named.length + report.ranges.length).toBeGreaterThan(0);
    if (report.named.length > 0) expect(screen.getByRole('heading', { name: 'Values that differ' })).toBeTruthy();
  });
});

describe('convert', () => {
  it('converts an FTX-1 document to the FT-3185 with its notes, then saves it as JSON and as YAML', async () => {
    const { p, session } = await openIn(FTX1);
    await fireEvent.click(tab('Convert'));
    await screen.findByRole('heading', { name: 'Convert to the other radio' });
    const region = regionsFor('FT-3185')[0];
    expect(region).toBeDefined();
    await fireEvent.change(screen.getByLabelText(/Region \(factory defaults of the FT-3185\)/), { target: { value: region } });
    await fireEvent.click(main().getByRole('button', { name: 'Convert' }));

    await screen.findByRole('heading', { name: 'Result: FTX-1 to FT-3185' });
    const conversion = session.state.conversion!;
    expect(asRec(conversion.result.document)['radio']).toBe('FT-3185');
    if (conversion.result.notes.length === 0) expect(screen.getByText('The conversion made no notes.')).toBeTruthy();
    else expect(main().getAllByRole('listitem')).toHaveLength(conversion.result.notes.length);

    await fireEvent.click(screen.getByRole('button', { name: 'Save document as JSON…' }));
    await waitFor(() => expect(p.saved).toHaveLength(1));
    await fireEvent.click(screen.getByRole('button', { name: 'Save document as YAML…' }));
    await waitFor(() => expect(p.saved).toHaveLength(2));
    expect(p.saved[0]?.mime).toBe('application/json');
    expect(p.saved[1]?.mime).toBe('application/yaml');
    for (const saved of p.saved) expect(documentFromYaml(saved.data as string)).toEqual(conversion.result.document);
  });

  it('converts an FT-3185 document to the FTX-1 (no region to choose) and continues editing the converted document', async () => {
    const { session } = await openIn(FT3185);
    await fireEvent.click(tab('Convert'));
    await screen.findByRole('heading', { name: 'Convert to the other radio' });
    expect(screen.queryByLabelText(/^Region/)).toBeNull();
    await fireEvent.click(main().getByRole('button', { name: 'Convert' }));
    await screen.findByRole('heading', { name: 'Result: FT-3185 to FTX-1' });

    await fireEvent.click(screen.getByRole('button', { name: 'Continue editing the converted document' }));
    expect(asRec(session.state.document!)['radio']).toBe('FTX-1');
    expect(session.state.dirty).toBe(true);
    expect(session.state.log.at(-1)).toBe('converted from FT-3185 to FTX-1');
  });

  it('merges into a file of the target radio chosen in the dialog, and removes it again', async () => {
    const { p } = await openIn(FTX1);
    await fireEvent.click(tab('Convert'));
    await screen.findByRole('heading', { name: 'Convert to the other radio' });
    p.next.push({ name: 'target.bin', bytes: readBytes('files', FT3185) });
    await fireEvent.click(screen.getByRole('button', { name: 'Merge into a FT-3185 file…' }));
    expect(await screen.findByText('target.bin')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
    expect(screen.queryByText('target.bin')).toBeNull();
  });

  it('shows the error of a template that is no codeplug', async () => {
    const { p, session } = await openIn(FTX1);
    await fireEvent.click(tab('Convert'));
    await screen.findByRole('heading', { name: 'Convert to the other radio' });
    p.next.push({ name: 'junk.bin', bytes: new Uint8Array([7, 7, 7]) });
    await fireEvent.click(screen.getByRole('button', { name: 'Merge into a FT-3185 file…' }));
    const alert = await screen.findByRole('alert');
    expect(textOf(alert)).toContain('junk.bin');
    expect(session.state.template).toBeNull();
  });
});
