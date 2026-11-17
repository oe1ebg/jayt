// @vitest-environment jsdom
// Unit tier: the channel grid (categories, rows, the detail form, create and delete) on a made-up FTX-1 image.
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import ChannelGrid from '../../src/components/ChannelGrid.svelte';
import { categories } from '../../src/channels.js';
import { createSession } from '../../src/session.js';
import type { Session } from '../../src/session.js';
import { ftx1Session } from './component-support.js';

afterEach(cleanup);

/** An image with one made-up memory channel in slot 1 (the core fills a new entry with its defaults). */
function withOneChannel(): Session {
  const session = ftx1Session();
  expect(session.setChannel('channels', 1, {})).toBe(true);
  return session;
}

describe('ChannelGrid', () => {
  it('shows an empty category list when no file is open', () => {
    const session = createSession();
    render(ChannelGrid, { props: { st: session.state, session } });
    expect(screen.getByRole('heading', { name: 'Channels' })).toBeTruthy();
    expect(screen.queryAllByRole('option')).toHaveLength(0);
    expect(screen.queryByRole('table')).toBeNull();
  });

  it('lists the categories of the file with their counts, and says an empty list is empty', () => {
    const session = ftx1Session();
    const st = session.state;
    render(ChannelGrid, { props: { st, session } });
    for (const c of categories(st.document!, session.lists())) {
      expect(screen.getByRole('option', { name: `${c.label} (${c.entries.length})` })).toBeTruthy();
    }
    expect(screen.getByText('This list is empty.')).toBeTruthy();
    expect(screen.queryByRole('table')).toBeNull();
  });

  // The slot error belongs to the "New entry in slot" form, so it shows in every state, with or without a selected entry.
  it('shows why a slot that is not a whole number is refused, also when no entry is selected', async () => {
    const session = ftx1Session();
    render(ChannelGrid, { props: { st: session.state, session } });
    await fireEvent.input(screen.getByLabelText(/New entry in slot/), { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(screen.getByRole('alert', { name: 'Slot error' }).textContent).toBe('enter a slot number (a whole number)');
  });

  it('marks the slot input invalid while the error shows, and clears error and marks after a valid entry', async () => {
    const session = ftx1Session();
    const spy = vi.spyOn(session, 'setChannel');
    render(ChannelGrid, { props: { st: session.state, session } });
    const slot = screen.getByLabelText(/New entry in slot/) as HTMLInputElement;
    expect(slot.hasAttribute('aria-invalid')).toBe(false);
    expect(slot.hasAttribute('aria-describedby')).toBe(false);

    await fireEvent.input(slot, { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    const alert = screen.getByRole('alert', { name: 'Slot error' });
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(slot.getAttribute('aria-invalid')).toBe('true');
    expect(slot.getAttribute('aria-describedby')).toBe(alert.id);
    expect(alert.id).not.toBe('');

    await fireEvent.input(slot, { target: { value: '1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(spy).toHaveBeenCalledWith('channels', 1, {});
    expect(screen.queryByRole('alert')).toBeNull();
    expect(slot.hasAttribute('aria-invalid')).toBe(false);
    expect(slot.hasAttribute('aria-describedby')).toBe(false);
    expect(slot.value).toBe('');
  });

  it('clears the slot error when the slot input is edited', async () => {
    const session = ftx1Session();
    render(ChannelGrid, { props: { st: session.state, session } });
    const slot = screen.getByLabelText(/New entry in slot/);
    await fireEvent.input(slot, { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    await fireEvent.input(slot, { target: { value: 'abcd' } });
    expect(screen.queryByRole('alert')).toBeNull();
    expect(slot.hasAttribute('aria-invalid')).toBe(false);
  });

  it('clears the slot error when an entry row is selected', async () => {
    const session = withOneChannel();
    render(ChannelGrid, { props: { st: session.state, session } });
    await fireEvent.input(screen.getByLabelText(/New entry in slot/), { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    await fireEvent.click(screen.getAllByRole('row')[1]!);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('clears the slot error when the category changes', async () => {
    const session = withOneChannel();
    const st = session.state;
    render(ChannelGrid, { props: { st, session } });
    const other = categories(st.document!, session.lists()).find((c) => c.id !== 'channels');
    expect(other).toBeDefined();
    await fireEvent.input(screen.getByLabelText(/New entry in slot/), { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    await fireEvent.change(screen.getByRole('combobox'), { target: { value: other!.id } });
    expect(screen.queryByRole('alert')).toBeNull();
    await fireEvent.change(screen.getByRole('combobox'), { target: { value: 'channels' } });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('shows exactly one alert for a refused slot while an entry is selected', async () => {
    const session = withOneChannel();
    render(ChannelGrid, { props: { st: session.state, session } });
    await fireEvent.click(screen.getAllByRole('row')[1]!);
    await fireEvent.input(screen.getByLabelText(/New entry in slot/), { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(screen.getByRole('alert', { name: 'Slot error' })).toBeTruthy();
  });

  it.each([['-1'], ['1.5'], ['   '], ['']])('refuses the slot %j with the same message and does not call the session', async (value) => {
    const session = ftx1Session();
    const spy = vi.spyOn(session, 'setChannel');
    render(ChannelGrid, { props: { st: session.state, session } });
    await fireEvent.input(screen.getByLabelText(/New entry in slot/), { target: { value } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(spy).not.toHaveBeenCalled();
    expect(screen.getByRole('alert', { name: 'Slot error' }).textContent).toBe('enter a slot number (a whole number)');
  });

  it('shows no slot error when the core refuses a valid-looking slot (setChannel returns false): the input keeps its text', async () => {
    const session = ftx1Session();
    const spy = vi.spyOn(session, 'setChannel').mockReturnValue(false);
    render(ChannelGrid, { props: { st: session.state, session } });
    const slot = screen.getByLabelText(/New entry in slot/) as HTMLInputElement;
    await fireEvent.input(slot, { target: { value: '999999' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(spy).toHaveBeenCalledWith('channels', 999999, {});
    expect(screen.queryByRole('alert')).toBeNull();
    expect(slot.value).toBe('999999');
  });

  it('refuses a slot that is not a whole number and creates one that is', async () => {
    const session = ftx1Session();
    const spy = vi.spyOn(session, 'setChannel');
    render(ChannelGrid, { props: { st: session.state, session } });
    const slot = screen.getByLabelText(/New entry in slot/) as HTMLInputElement;
    await fireEvent.input(slot, { target: { value: 'abc' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(spy).not.toHaveBeenCalled();

    await fireEvent.input(slot, { target: { value: '1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    expect(spy).toHaveBeenCalledWith('channels', 1, {});
    expect(session.state.log).toContain('created channels slot 1');
    expect(slot.value).toBe('');
  });

  it('shows a channel row, opens its detail form on click and applies only what changed', async () => {
    const session = withOneChannel();
    const spy = vi.spyOn(session, 'setChannel');
    render(ChannelGrid, { props: { st: session.state, session } });
    const rows = screen.getAllByRole('row');
    expect(rows).toHaveLength(2); // header and one entry
    await fireEvent.click(rows[1]!);
    const detail = screen.getByRole('complementary');
    expect(within(detail).getByRole('heading', { level: 3 }).textContent).toMatch(/^Memory channels, /);

    // nothing edited: Apply changes nothing
    await fireEvent.click(within(detail).getByRole('button', { name: 'Apply' }));
    expect(spy).not.toHaveBeenCalled();

    // a text field is edited: only that field reaches the session
    const text = within(detail).getAllByRole('textbox').find((t) => !(t as HTMLInputElement).disabled && t.getAttribute('inputmode') === 'text');
    expect(text).toBeDefined();
    await fireEvent.input(text!, { target: { value: 'MADE-UP' } });
    spy.mockReturnValue(true);
    await fireEvent.click(within(detail).getByRole('button', { name: 'Apply' }));
    expect(spy).toHaveBeenCalledTimes(1);
    expect(Object.keys(spy.mock.calls[0]![2])).toHaveLength(1);
  });

  it('deletes the selected channel', async () => {
    const session = withOneChannel();
    render(ChannelGrid, { props: { st: session.state, session } });
    await fireEvent.click(screen.getAllByRole('row')[1]!);
    await fireEvent.click(screen.getByRole('button', { name: 'Delete this entry' }));
    expect(session.state.log.some((l) => l.startsWith('removed 1 from channels'))).toBe(true);
  });
});
