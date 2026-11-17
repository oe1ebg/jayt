// @vitest-environment jsdom
// Unit tier: the settings form. CT-3: an enum setting that holds a raw number (a code the spec has no name for) is shown as
// such and is replaced by a name through the form; the value the form hands to the session is the name.
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import SettingsForm from '../../src/components/SettingsForm.svelte';
import { createSession } from '../../src/session.js';
import { documentSession, firstEnum, ft3185Session, ftx1Session, literal } from './component-support.js';

afterEach(cleanup);

const enumSelect = (name: string, key: string): HTMLSelectElement =>
  screen.getByRole('combobox', { name: new RegExp(`^${literal(name).source}\\s*${literal(key).source}$`) }) as HTMLSelectElement;

describe('SettingsForm', () => {
  it('says so when the file has no settings (a memory-channel image)', () => {
    const session = ftx1Session();
    render(SettingsForm, { props: { st: session.state, session } });
    expect(screen.getByRole('heading', { name: 'Settings' })).toBeTruthy();
    expect(screen.getByText(/This file has no settings/)).toBeTruthy();
    expect(screen.queryByRole('searchbox')).toBeNull();
  });

  it('shows nothing to edit when no file is open', () => {
    const session = createSession();
    render(SettingsForm, { props: { st: session.state, session } });
    expect(screen.getByText(/This file has no settings/)).toBeTruthy();
  });

  it('lists the settings of the file, with the count and a filter', async () => {
    const session = ft3185Session();
    render(SettingsForm, { props: { st: session.state, session } });
    expect(screen.getByRole('searchbox')).toBeTruthy();
    expect(screen.getByText(/settings shown/)).toBeTruthy();
    const { field } = firstEnum(session);
    expect(enumSelect(field.def.name, field.def.key).value).toBe(String(field.value));

    await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'zzz-matches-nothing' } });
    expect(screen.getByText(/^0 settings shown/)).toBeTruthy();
  });

  it('works on a radio document too', () => {
    const session = documentSession();
    render(SettingsForm, { props: { st: session.state, session } });
    expect(screen.getByRole('searchbox')).toBeTruthy();
  });

  it('hands the picked name of an enum to the session', async () => {
    const session = ft3185Session();
    const { field, other } = firstEnum(session);
    const spy = vi.spyOn(session, 'setSetting');
    render(SettingsForm, { props: { st: session.state, session } });
    const select = enumSelect(field.def.name, field.def.key);
    await fireEvent.change(select, { target: { value: other } });
    expect(spy).toHaveBeenCalledWith(field.def.path, other);
    expect(session.state.dirty).toBe(true);
  });

  it('CT-3: shows a raw number of an enum as "no name" and replaces it by a name', async () => {
    const session = ft3185Session();
    const { field, other } = firstEnum(session);
    // the number goes through the session like the form sends it (coerceInput takes whole numbers for an enum)
    expect(session.setSetting(field.def.path, 250)).toBe(true);
    const raw = (session.state.document as unknown as { settings: Record<string, unknown> }).settings;
    expect(JSON.stringify(raw)).toContain('250');

    const spy = vi.spyOn(session, 'setSetting');
    render(SettingsForm, { props: { st: session.state, session } });
    const select = enumSelect(field.def.name, field.def.key);
    expect(select.value).toBe('250');
    expect(screen.getByRole('option', { name: '250 (no name)' })).toBeTruthy();
    expect(screen.getByText(/has no name in the spec; pick a name to replace it/)).toBeTruthy();

    await fireEvent.change(select, { target: { value: other } });
    expect(spy).toHaveBeenCalledWith(field.def.path, other);
  });

  it('shows the refusal of the session next to the setting', async () => {
    const session = ft3185Session();
    const { field, other } = firstEnum(session);
    vi.spyOn(session, 'setSetting').mockReturnValue(false);
    render(SettingsForm, { props: { st: session.state, session } });
    await fireEvent.change(enumSelect(field.def.name, field.def.key), { target: { value: other } });
    expect(screen.getByRole('alert').textContent).toBe('refused');
  });
});
