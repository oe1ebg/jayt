// @vitest-environment jsdom
// Unit tier: the overview (check of the input, check of the edited document, the facts of the file).
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import Overview from '../../src/components/Overview.svelte';
import { createSession } from '../../src/session.js';
import { formatBytes } from '../../src/format.js';
import { documentSession, firstEnum, ft3185Session, ftx1Session } from './component-support.js';

afterEach(cleanup);

describe('Overview', () => {
  it('shows nothing when no file is open', () => {
    const session = createSession();
    render(Overview, { props: { st: session.state, session } });
    expect(screen.queryByRole('heading')).toBeNull();
  });

  it('shows the check and the facts of an opened file', () => {
    const session = ftx1Session('overview.bin');
    const st = session.state;
    render(Overview, { props: { st, session } });
    expect(screen.getByRole('heading', { name: 'Check' })).toBeTruthy();
    expect(screen.getByText(/The file/, { selector: 'p' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'The file' })).toBeTruthy();
    expect(screen.getByText('overview.bin', { selector: 'dd' })).toBeTruthy();
    expect(screen.getByText(`${formatBytes(st.source!.bytes.length)} (${st.source!.bytes.length} bytes)`)).toBeTruthy();
    expect(screen.getByText('Format')).toBeTruthy();
    expect(screen.getByText(st.source!.detected!.format, { selector: 'dd' })).toBeTruthy();
    expect(screen.getByText('FTX-1', { selector: 'dd' })).toBeTruthy();
    // nothing was edited: no second check, no edit log
    expect(screen.queryByRole('heading', { name: 'Check of the edited document' })).toBeNull();
  });

  it('calls a radio document a document and lists no format facts for it', () => {
    const session = documentSession();
    render(Overview, { props: { st: session.state, session } });
    expect(screen.getByText(/The document/, { selector: 'p' })).toBeTruthy();
    expect(screen.queryByText('Format')).toBeNull();
  });

  it('adds the check of the edited document and the edit log after an edit', () => {
    const session = ft3185Session();
    const { field, other } = firstEnum(session);
    expect(session.setSetting(field.def.path, other)).toBe(true);
    render(Overview, { props: { st: session.state, session } });
    expect(screen.getByRole('heading', { name: 'Check of the edited document' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Edits' })).toBeTruthy();
    expect(screen.getAllByRole('listitem').some((li) => (li.textContent ?? '').includes(`setting ${field.def.path}`))).toBe(true);
  });
});
