// @vitest-environment jsdom
// Integration tier, component flows over conformance/ files: open a file, the findings of check, edit a channel, edit a
// setting, export and import. The whole App is mounted over the fake platform of tests/support and driven the way a person
// does it (roles, names, visible text, fireEvent). No radio, no port.
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { channelLists, check, documentFromYaml } from 'jayt';
import type { RadioDocument } from 'jayt';
import { afterEach, describe, expect, it } from 'vitest';
import { asRec, getPath, radioOf } from '../../src/doc.js';
import { summarize } from '../../src/findings.js';
import { buildForm, coerceInput, isRawEnum } from '../../src/settingsForm.js';
import type { FieldState } from '../../src/settingsForm.js';
import { createSession } from '../../src/session.js';
import { byteFixtures, exportCountry, readBytes, readJson, stem } from '../support/conformance.js';
import { fakePlatform } from '../support/samples.js';
import { mountApp, textOf } from './componentHarness.js';

afterEach(() => cleanup());

const FTX1 = 'synthetic_ftx1_image_basic.bin';
const FT3185 = 'synthetic_ft3185_image_basic.bin';
const FT3185_SETTINGS = 'synthetic_ft3185_image_settings.bin';

const tab = (name: string): HTMLElement => within(screen.getByRole('navigation', { name: 'Views' })).getByRole('button', { name });

/** A platform whose next file dialog answers with a conformance fixture. */
function platformWith(name: string) {
  const p = fakePlatform();
  p.next.push({ name, bytes: readBytes('files', name) });
  return p;
}

/** The label text of a setting the way the form shows it: its name, then its dictionary key. */
function settingLabel(f: FieldState): (content: string) => boolean {
  const want = `${f.def.name} ${f.def.key}`;
  return (content) => content.replace(/\s+/g, ' ').trim() === want;
}

function allFields(doc: RadioDocument): FieldState[] {
  return buildForm(doc, radioOf(doc)).groups.flatMap((g) => g.subgroups.flatMap((sg) => sg.fields));
}

const settingsDoc = (() => {
  const s = createSession();
  s.open(FT3185_SETTINGS, readBytes('files', FT3185_SETTINGS));
  return s.state.document!;
})();
/** An enum setting that has a name for its stored value and at least one other name. */
const enumField = allFields(settingsDoc).find((f) => f.def.type === 'enum' && !isRawEnum(f.def, f.value) && (f.def.values?.length ?? 0) > 1);
/** A number setting (int or code) to type something wrong into. */
const numberField = allFields(settingsDoc).find((f) => f.def.type === 'int' || f.def.type === 'code');

const channelsList = channelLists('ftx1').lists.find((l) => l.list === 'channels');

describe('open a file', () => {
  it('shows the welcome page first, then the Overview of the file the dialog gave, found by content', async () => {
    const p = platformWith(FTX1);
    const session = mountApp(p);
    expect(screen.getByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
    expect(screen.queryByRole('navigation', { name: 'Views' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    await screen.findByRole('navigation', { name: 'Views' });

    const info = readJson<{ format: string; radio: string }>('files', `${stem(FTX1)}.info.json`);
    expect(session.state.source?.detected?.format).toBe(info.format);
    expect(screen.getAllByText(FTX1).length).toBeGreaterThan(0);
    expect(screen.getAllByText(info.format).length).toBeGreaterThan(0);
    expect(tab('Overview').getAttribute('aria-current')).toBe('page');
    expect(screen.queryByRole('heading', { name: 'Open a codeplug file' })).toBeNull();
  });

  it('stays on the welcome page when the user cancels the dialog', async () => {
    mountApp(fakePlatform());
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    expect(screen.getByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
  });

  it('shows the error of a file that is no codeplug and lets the user dismiss it', async () => {
    const p = fakePlatform();
    p.next.push({ name: 'junk.bin', bytes: new Uint8Array([1, 2, 3]) });
    const session = mountApp(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    const alert = await screen.findByRole('alert');
    expect(session.state.source).toBeNull();
    expect(session.state.error).not.toBeNull();
    expect(textOf(alert)).toContain('junk.bin');
    await fireEvent.click(within(alert).getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
    expect(screen.getByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
  });

  it('closes the file back to the welcome page', async () => {
    const session = mountApp(platformWith(FTX1));
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    await screen.findByRole('navigation', { name: 'Views' });
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(session.state.source).toBeNull();
    expect(screen.getByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
  });
});

describe('the findings of check, shown first', () => {
  const names = byteFixtures('files');

  it('has fixtures with findings and fixtures without', () => {
    const counts = names.map((n) => check(readBytes('files', n)).findings.length);
    expect(counts.some((c) => c > 0)).toBe(true);
    expect(counts.some((c) => c === 0)).toBe(true);
  });

  describe.each(names)('%s', (name) => {
    it('shows the headline and one row for every finding of the core', () => {
      const bytes = readBytes('files', name);
      const country = exportCountry(name);
      const session = createSession();
      expect(session.open(name, bytes, country ? { country } : {})).toBe(true);
      mountApp(fakePlatform(), session);

      const summary = summarize(check(bytes));
      expect(screen.getByRole('heading', { name: 'Check' })).toBeTruthy();
      expect(screen.getAllByText((content) => content.replace(/\s+/g, ' ').endsWith(`: ${summary.headline}.`)).length).toBeGreaterThan(0);
      if (summary.items.length === 0) {
        expect(screen.queryByRole('table')).toBeNull();
        return;
      }
      const table = screen.getByRole('table');
      expect(within(table).getAllByRole('row')).toHaveLength(summary.items.length + 1);
      for (const code of new Set(summary.items.map((i) => i.code))) {
        const n = summary.items.filter((i) => i.code === code).length;
        expect(within(table).getAllByText(code), code).toHaveLength(n);
      }
      expect(within(table).queryAllByText('error')).toHaveLength(summary.errors);
      expect(within(table).queryAllByText('warning')).toHaveLength(summary.warnings);
    });
  });
});

describe('edit a channel', () => {
  async function openChannels() {
    const session = mountApp(platformWith(FTX1));
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    await screen.findByRole('navigation', { name: 'Views' });
    await fireEvent.click(tab('Channels'));
    await screen.findByRole('heading', { name: 'Channels' });
    return session;
  }
  const nameOfSlot = (doc: RadioDocument | null, slot: number): unknown =>
    (getPath(doc, 'channels') as Array<Record<string, unknown>>).find((e) => e['slot'] === slot)?.['name'];

  it('renames a channel, shows it as edited, lists the edit in the Overview, and undoes it', async () => {
    const session = await openChannels();
    expect(nameOfSlot(session.state.document, 0)).toBe('ALPHA');
    await fireEvent.click(screen.getByRole('row', { name: /ALPHA/ }));

    const name = screen.getByLabelText('name') as HTMLInputElement;
    expect(name.value).toBe('ALPHA');
    expect((screen.getByLabelText('slot') as HTMLInputElement).disabled).toBe(true);
    await fireEvent.input(name, { target: { value: 'ALPH2' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Apply' }));

    expect(nameOfSlot(session.state.document, 0)).toBe('ALPH2');
    expect(session.state.dirty).toBe(true);
    expect(screen.getByText('edited')).toBeTruthy();
    expect(screen.getByRole('row', { name: /ALPH2/ })).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Revert' }) as HTMLButtonElement).disabled).toBe(false);

    await fireEvent.click(tab('Overview'));
    expect(screen.getByRole('heading', { name: 'Check of the edited document' })).toBeTruthy();
    expect(screen.getByText(session.state.log[0]!)).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(nameOfSlot(session.state.document, 0)).toBe('ALPHA');
    expect(session.state.dirty).toBe(false);
    expect((screen.getByRole('button', { name: 'Revert' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('refuses a value that is no number and changes nothing', async () => {
    const session = await openChannels();
    await fireEvent.click(screen.getByRole('row', { name: /ALPHA/ }));
    await fireEvent.input(screen.getByLabelText('freq_hz'), { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Apply' }));
    // the form names the field, or the core refuses the text: either way an alert is shown and the document is untouched
    expect(screen.getAllByRole('alert').length).toBeGreaterThan(0);
    expect(session.state.dirty).toBe(false);
  });

  it.skipIf(!channelsList?.delete)('removes a channel with Delete this entry', async () => {
    const session = await openChannels();
    await fireEvent.click(screen.getByRole('row', { name: /BRAVO 2/ }));
    await fireEvent.click(screen.getByRole('button', { name: 'Delete this entry' }));
    expect(nameOfSlot(session.state.document, 1)).toBeUndefined();
    expect(screen.queryByRole('row', { name: /BRAVO 2/ })).toBeNull();
    expect(session.state.dirty).toBe(true);
  });

  // The slot error belongs to the "New entry in slot" form, so it shows while no entry is selected, too.
  it('shows why a slot that is no number is refused, also while no entry is selected', async () => {
    const session = await openChannels();
    await fireEvent.input(screen.getByLabelText('New entry in slot'), { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(session.state.dirty).toBe(false);
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(textOf(screen.getByRole('alert', { name: 'Slot error' }))).toBe('enter a slot number (a whole number)');
  });

  it.skipIf(!channelsList?.create)('clears the slot error and its marks after a valid entry', async () => {
    const session = await openChannels();
    const slot = screen.getByLabelText('New entry in slot') as HTMLInputElement;
    await fireEvent.input(slot, { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(slot.getAttribute('aria-invalid')).toBe('true');

    await fireEvent.input(slot, { target: { value: '5' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(session.state.dirty).toBe(true);
    // named query: under jsdom the re-check of the new bytes can add a report alert of its own, which says nothing about the slot form
    expect(screen.queryByRole('alert', { name: 'Slot error' })).toBeNull();
    expect(slot.hasAttribute('aria-invalid')).toBe(false);
    expect(slot.hasAttribute('aria-describedby')).toBe(false);
    expect(slot.value).toBe('');
  });

  it.skipIf(!channelsList?.create)('creates an entry in a free slot and changes nothing for a slot that is no number', async () => {
    const session = await openChannels();
    const slot = screen.getByLabelText('New entry in slot');
    await fireEvent.input(slot, { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(session.state.dirty).toBe(false);

    await fireEvent.input(slot, { target: { value: '5' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    const slots = (getPath(session.state.document, 'channels') as Array<Record<string, unknown>>).map((e) => e['slot']);
    expect(slots).toContain(5);
    expect(session.state.dirty).toBe(true);
  });
});

describe('edit a setting', () => {
  async function openSettings() {
    const session = mountApp(platformWith(FT3185_SETTINGS));
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    await screen.findByRole('navigation', { name: 'Views' });
    await fireEvent.click(tab('Settings'));
    await screen.findByRole('heading', { name: 'Settings' });
    return session;
  }

  it.skipIf(!enumField)('picks another name of an enum setting and the document holds the value', async () => {
    const f = enumField!;
    const next = f.def.values!.find((v) => String(v) !== String(f.value))!;
    const coerced = coerceInput(f.def, String(next));
    expect(coerced.ok).toBe(true);
    if (!coerced.ok) return;
    const session = await openSettings();

    const select = screen.getAllByLabelText(settingLabel(f)).find((el): el is HTMLSelectElement => el instanceof HTMLSelectElement)!;
    expect(select.value).toBe(String(f.value));
    await fireEvent.change(select, { target: { value: String(next) } });

    expect(getPath(asRec(session.state.document!)['settings'], f.def.path)).toBe(coerced.value);
    expect(session.state.dirty).toBe(true);
    expect(session.state.log).toHaveLength(1);
    expect(select.value).toBe(String(next));
    expect(screen.getByText('edited')).toBeTruthy();
    // no alert check: under jsdom the re-check of the edited bytes can report a Uint8Array of another realm, which says nothing
    // about the setting edit
  });

  it.skipIf(!numberField)('shows the reason when a number setting is given text, and keeps the document', async () => {
    const f = numberField!;
    const reason = coerceInput(f.def, 'abc');
    expect(reason.ok).toBe(false);
    if (reason.ok) return;
    const session = await openSettings();

    const input = screen.getAllByLabelText(settingLabel(f)).find((el): el is HTMLInputElement => el instanceof HTMLInputElement)!;
    await fireEvent.change(input, { target: { value: 'abc' } });
    expect(textOf(screen.getByRole('alert'))).toBe(reason.error);
    expect(session.state.dirty).toBe(false);
  });

  it('filters the settings, and says so when nothing matches', async () => {
    await openSettings();
    await fireEvent.input(screen.getByRole('searchbox', { name: 'Filter' }), { target: { value: 'zzzzqqqq' } });
    expect(screen.getByText(/^0 settings shown/)).toBeTruthy();
  });
});

describe('export and import', () => {
  async function openExport(name = FT3185) {
    const p = platformWith(name);
    const session = mountApp(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    await screen.findByRole('navigation', { name: 'Views' });
    await fireEvent.click(tab('Export / import'));
    await screen.findByRole('heading', { name: 'Export the document' });
    return { p, session };
  }

  it('saves the document as JSON and as YAML; reading either gives the working document back', async () => {
    const { p, session } = await openExport();
    await fireEvent.click(screen.getByRole('button', { name: 'Save as JSON…' }));
    await waitFor(() => expect(p.saved).toHaveLength(1));
    await fireEvent.click(screen.getByRole('button', { name: 'Save as YAML…' }));
    await waitFor(() => expect(p.saved).toHaveLength(2));
    expect(p.saved[0]?.mime).toBe('application/json');
    expect(p.saved[1]?.mime).toBe('application/yaml');
    for (const saved of p.saved) expect(documentFromYaml(saved.data as string)).toEqual(session.state.document);
  });

  it('leaves unknown_hex out of the export when the user unticks it, and the checkbox is there only when the file has it', async () => {
    const { p, session } = await openExport();
    const box = screen.queryByRole('checkbox', { name: /Include unknown_hex/ });
    expect(box !== null).toBe(session.hasUnknownHex());
    if (!box) return;
    await fireEvent.click(box);
    await fireEvent.click(screen.getByRole('button', { name: 'Save as JSON…' }));
    await waitFor(() => expect(p.saved).toHaveLength(1));
    expect('unknown_hex' in asRec(documentFromYaml(p.saved[0]!.data as string))).toBe(false);
  });

  it('imports an edited document pasted as text, as one edit that can be undone', async () => {
    const { session } = await openExport(FTX1);
    const exported = session.documentText('json');
    expect(exported.ok).toBe(true);
    const doc = JSON.parse(exported.ok ? exported.value : '{}') as Record<string, unknown>;
    (doc['channels'] as Array<Record<string, unknown>>)[0]!['name'] = 'ALPH3';

    const button = screen.getByRole('button', { name: 'Import the pasted text' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    await fireEvent.input(screen.getByLabelText('Or paste JSON or YAML'), { target: { value: JSON.stringify(doc) } });
    expect(button.disabled).toBe(false);
    await fireEvent.click(button);

    const channels = getPath(session.state.document, 'channels') as Array<Record<string, unknown>>;
    expect(channels[0]?.['name']).toBe('ALPH3');
    expect(session.state.dirty).toBe(true);
    expect(session.state.log.at(-1)).toBe('imported pasted document');
    await fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect((getPath(session.state.document, 'channels') as Array<Record<string, unknown>>)[0]?.['name']).toBe('ALPHA');
  });

  it('imports a document file from the dialog', async () => {
    const { p, session } = await openExport(FTX1);
    const exported = session.documentText('yaml');
    expect(exported.ok).toBe(true);
    const text = (exported.ok ? exported.value : '').replace('ALPHA', 'ALPH4');
    expect(text).toContain('ALPH4');
    p.next.push({ name: 'edited.yaml', bytes: new TextEncoder().encode(text) });
    await fireEvent.click(screen.getByRole('button', { name: 'Import a JSON or YAML file…' }));
    await waitFor(() => expect(session.state.dirty).toBe(true));
    expect((getPath(session.state.document, 'channels') as Array<Record<string, unknown>>)[0]?.['name']).toBe('ALPH4');
    expect(session.state.log.at(-1)).toBe('imported edited.yaml');
  });

  it('refuses text that is no radio document and keeps the document', async () => {
    const { session } = await openExport(FTX1);
    const before = session.state.document;
    await fireEvent.input(screen.getByLabelText('Or paste JSON or YAML'), { target: { value: 'radio: [FTX-1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Import the pasted text' }));
    const alert = screen.getByRole('alert');
    expect(session.state.error).not.toBeNull();
    expect(textOf(alert)).toContain(session.state.error!);
    expect(session.state.document).toBe(before);
    expect(session.state.dirty).toBe(false);
  });

  it('builds the file from the document and offers it for saving; the unedited document gives the very bytes', async () => {
    const { p, session } = await openExport(FT3185);
    // a file whose check has errors is built only when forced
    if (check(readBytes('files', FT3185)).findings.some((f) => f.severity === 'error')) {
      await fireEvent.click(screen.getByRole('checkbox', { name: /Force \(build even with check errors\)/ }));
    }
    await fireEvent.click(screen.getByRole('button', { name: 'Build' }));
    expect(session.state.built).not.toBeNull();
    const built = session.state.built!;
    expect(Buffer.from(built.result.data).equals(Buffer.from(readBytes('files', FT3185)))).toBe(true);
    expect(screen.getByText(/^Built .*: \d+ errors, \d+ warnings in the check of the built file\./)).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: `Save ${built.name}…` }));
    await waitFor(() => expect(p.saved).toHaveLength(1));
    expect(p.saved[0]?.name).toBe(built.name);
    expect(p.saved[0]?.data).toEqual(built.result.data);
  });
});
