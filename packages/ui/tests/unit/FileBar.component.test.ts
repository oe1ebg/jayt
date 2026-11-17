// @vitest-environment jsdom
// Unit tier: the file bar (open, name, format chips, undo / redo / revert / close) on made-up files.
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import FileBar from '../../src/components/FileBar.svelte';
import { createSession } from '../../src/session.js';
import { ft3185Session, ftx1Session, firstEnum } from './component-support.js';

afterEach(cleanup);

describe('FileBar', () => {
  it('offers only Open when no file is open', async () => {
    const session = createSession();
    const onopen = vi.fn();
    render(FileBar, { props: { st: session.state, session, onopen } });
    await fireEvent.click(screen.getByRole('button', { name: 'Open…' }));
    expect(onopen).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();
  });

  it('shows the name, the radio and the format of the open file, with nothing to undo yet', () => {
    const session = ftx1Session('my-file.bin');
    render(FileBar, { props: { st: session.state, session, onopen: () => undefined } });
    expect(screen.getByText('my-file.bin')).toBeTruthy();
    expect(screen.getByText('FTX-1')).toBeTruthy();
    expect(screen.getByText(session.state.source?.detected?.format ?? 'missing')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Undo' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Redo' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Revert' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByText('edited')).toBeNull();
  });

  it('marks an edit and undoes it, redoes it and reverts it through the session', async () => {
    const session = ft3185Session();
    const { field, other } = firstEnum(session);
    expect(session.setSetting(field.def.path, other)).toBe(true);
    const view = render(FileBar, { props: { st: session.state, session, onopen: () => undefined } });
    expect(screen.getByText('edited')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(session.state.dirty).toBe(false);
    await view.rerender({ st: session.state });
    expect((screen.getByRole('button', { name: 'Redo' }) as HTMLButtonElement).disabled).toBe(false);

    await fireEvent.click(screen.getByRole('button', { name: 'Redo' }));
    expect(session.state.dirty).toBe(true);
    await view.rerender({ st: session.state });

    await fireEvent.click(screen.getByRole('button', { name: 'Revert' }));
    expect(session.state.dirty).toBe(false);
    expect(session.state.log).toEqual([]);
  });

  it('closes the file', async () => {
    const session = ftx1Session();
    render(FileBar, { props: { st: session.state, session, onopen: () => undefined } });
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(session.state.source).toBeNull();
  });
});
