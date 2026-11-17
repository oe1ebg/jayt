// @vitest-environment jsdom
// Unit tier: the comparison view. The second file is opened through the fake platform, as the user does it.
import { build } from 'jayt';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import DiffView from '../../src/components/DiffView.svelte';
import { createSession } from '../../src/session.js';
import { fakePlatform, ft3185Image } from '../support/samples.js';
import { documentSession, ft3185Session, firstEnum } from './component-support.js';

afterEach(cleanup);

const europe = (): Uint8Array => build({ radio: 'FT-3185', source: { format: 'ft3185_image' } } as never, { region: 'Europe' }).data;

describe('DiffView', () => {
  it('asks for a codeplug file when none is open or a document is', () => {
    const none = createSession();
    render(DiffView, { props: { st: none.state, session: none, platform: fakePlatform() } });
    expect(screen.getByText(/The comparison needs a codeplug file/)).toBeTruthy();
    cleanup();
    const doc = documentSession();
    render(DiffView, { props: { st: doc.state, session: doc, platform: fakePlatform() } });
    expect(screen.getByText(/The comparison needs a codeplug file/)).toBeTruthy();
  });

  it('invites a second file, and cannot compare with edits that do not exist', () => {
    const session = ft3185Session('first.bin');
    render(DiffView, { props: { st: session.state, session, platform: fakePlatform() } });
    expect(screen.getByText(/Pick a second file to compare with/)).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Compare with the file built from my edits' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('reports identical files', async () => {
    const session = ft3185Session('first.bin');
    const platform = fakePlatform();
    platform.next.push({ name: 'same.bin', bytes: ft3185Image() });
    const view = render(DiffView, { props: { st: session.state, session, platform } });
    await fireEvent.click(screen.getByRole('button', { name: 'Compare with another file…' }));
    await waitFor(() => expect(session.state.diff).not.toBeNull());
    await view.rerender({ st: session.state });
    expect(screen.getByText('The two files are identical in every value and byte.')).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'first.bin ↔ same.bin' })).toBeTruthy();
  });

  it('lists what differs between two files', async () => {
    const session = ft3185Session('first.bin');
    const platform = fakePlatform();
    platform.next.push({ name: 'other.bin', bytes: europe() });
    const view = render(DiffView, { props: { st: session.state, session, platform } });
    await fireEvent.click(screen.getByRole('button', { name: 'Compare with another file…' }));
    await waitFor(() => expect(session.state.diff).not.toBeNull());
    await view.rerender({ st: session.state });
    expect(session.state.diff?.differs).toBe(true);
    expect(screen.queryByText('The two files are identical in every value and byte.')).toBeNull();
    expect(screen.getAllByRole('table').length).toBeGreaterThan(0);
  });

  it('compares with the file built from the edits once there are edits', async () => {
    const session = ft3185Session('first.bin');
    const { field, other } = firstEnum(session);
    expect(session.setSetting(field.def.path, other)).toBe(true);
    const view = render(DiffView, { props: { st: session.state, session, platform: fakePlatform() } });
    const button = screen.getByRole('button', { name: 'Compare with the file built from my edits' }) as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    await fireEvent.click(button);
    await view.rerender({ st: session.state });
    expect(screen.getByRole('heading', { name: 'first.bin ↔ built from the edited document' })).toBeTruthy();
    expect(session.state.diff?.differs).toBe(true);
  });
});
