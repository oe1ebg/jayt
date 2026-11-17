// @vitest-environment jsdom
// Unit tier: export, import and build of the open file, through the fake platform (saves are recorded, nothing is written).
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import ExportImport from '../../src/components/ExportImport.svelte';
import { createSession } from '../../src/session.js';
import { fakePlatform } from '../support/samples.js';
import { ft3185Session } from './component-support.js';

afterEach(cleanup);

describe('ExportImport', () => {
  it('shows its three sections, with an empty paste box and nothing built', () => {
    const session = ft3185Session();
    render(ExportImport, { props: { st: session.state, session, platform: fakePlatform() } });
    for (const h of ['Export the document', 'Import a document', 'Build a file']) expect(screen.getByRole('heading', { name: h })).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Import the pasted text' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByText(/^Built /)).toBeNull();
  });

  it('works without an open file: exporting and building say so through the session', async () => {
    const session = createSession();
    render(ExportImport, { props: { st: session.state, session, platform: fakePlatform() } });
    await fireEvent.click(screen.getByRole('button', { name: 'Build' }));
    expect(session.state.error).toBe('no file is open');
    expect(screen.getByText(/There is no file to use as a template/)).toBeTruthy();
  });

  it('saves the document as JSON and as YAML through the platform', async () => {
    const session = ft3185Session('radio.bin');
    const platform = fakePlatform();
    render(ExportImport, { props: { st: session.state, session, platform } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save as JSON…' }));
    await waitFor(() => expect(platform.saved).toHaveLength(1));
    expect(platform.saved[0]?.mime).toBe('application/json');
    expect(platform.saved[0]?.name.endsWith('.json')).toBe(true);
    await fireEvent.click(screen.getByRole('button', { name: 'Save as YAML…' }));
    await waitFor(() => expect(platform.saved).toHaveLength(2));
    expect(platform.saved[1]?.mime).toBe('application/yaml');
  });

  it('imports pasted text as an undoable edit, and refuses text that is no document', async () => {
    const session = ft3185Session();
    const text = session.documentText('json');
    if (!text.ok) throw new Error(text.error);
    render(ExportImport, { props: { st: session.state, session, platform: fakePlatform() } });
    const box = screen.getByLabelText('Or paste JSON or YAML');
    const button = screen.getByRole('button', { name: 'Import the pasted text' }) as HTMLButtonElement;

    await fireEvent.input(box, { target: { value: '{ not a document' } });
    expect(button.disabled).toBe(false);
    await fireEvent.click(button);
    expect(session.state.error).toContain('pasted document');
    expect(session.state.canUndo).toBe(false);

    await fireEvent.input(box, { target: { value: text.value } });
    await fireEvent.click(button);
    expect(session.state.log).toContain('imported pasted document');
    expect(session.state.canUndo).toBe(true);
  });

  it('builds the file, tells the result and saves it', async () => {
    const session = ft3185Session('radio.bin');
    const platform = fakePlatform();
    const view = render(ExportImport, { props: { st: session.state, session, platform } });
    await fireEvent.click(screen.getByRole('button', { name: 'Build' }));
    expect(session.state.built).not.toBeNull();
    await view.rerender({ st: session.state });
    expect(screen.getByText(/^Built .*errors, .*warnings in the check of the built file/)).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: `Save ${session.state.built!.name}…` }));
    await waitFor(() => expect(platform.saved).toHaveLength(1));
    expect(platform.saved[0]?.mime).toBe('application/octet-stream');
  });

  it('shows no result and keeps the error when the build is refused', async () => {
    const session = ft3185Session();
    render(ExportImport, { props: { st: session.state, session, platform: fakePlatform() } });
    await fireEvent.input(screen.getByLabelText(/Target format/), { target: { value: 'no_such_format' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Build' }));
    expect(session.state.built).toBeNull();
    expect(session.state.error).not.toBeNull();
  });
});
