// @vitest-environment jsdom
// Unit tier: conversion to the other radio, with an optional template file opened through the fake platform.
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import ConvertPanel from '../../src/components/ConvertPanel.svelte';
import { createSession } from '../../src/session.js';
import { fakePlatform, ftx1Image } from '../support/samples.js';
import { ft3185Session, ftx1Session } from './component-support.js';

afterEach(cleanup);

describe('ConvertPanel', () => {
  it('offers nothing but its heading when no file is open', () => {
    const session = createSession();
    render(ConvertPanel, { props: { st: session.state, session, platform: fakePlatform() } });
    expect(screen.getByRole('heading', { name: 'Convert to the other radio' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Convert' })).toBeNull();
  });

  it('names the other radio and offers the regions of the FT-3185 for an FTX-1 file', () => {
    const session = ftx1Session();
    render(ConvertPanel, { props: { st: session.state, session, platform: fakePlatform() } });
    expect(screen.getByText('FT-3185', { selector: 'strong' })).toBeTruthy();
    expect(screen.getByRole('combobox', { name: /Region/ })).toBeTruthy();
    expect(screen.getByRole('option', { name: '(none)' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Merge into a FT-3185 file…' })).toBeTruthy();
    expect(screen.getByText(/a region is needed to build a file/)).toBeTruthy();
  });

  it('converts an FT-3185 document to the FTX-1, saves it and keeps editing it', async () => {
    const session = ft3185Session('radio.bin');
    const platform = fakePlatform();
    const view = render(ConvertPanel, { props: { st: session.state, session, platform } });
    expect(screen.getByText('FTX-1', { selector: 'strong' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Convert' }));
    expect(session.state.conversion).not.toBeNull();
    await view.rerender({ st: session.state });
    expect(screen.getByRole('heading', { name: 'Result: FT-3185 to FTX-1' })).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Save document as JSON…' }));
    await waitFor(() => expect(platform.saved).toHaveLength(1));
    expect(platform.saved[0]?.mime).toBe('application/json');

    await fireEvent.click(screen.getByRole('button', { name: 'Continue editing the converted document' }));
    expect(session.state.log).toContain('converted from FT-3185 to FTX-1');
  });

  it('merges into a template file and removes it again', async () => {
    const session = ft3185Session();
    const platform = fakePlatform();
    platform.next.push({ name: 'target.bin', bytes: ftx1Image() });
    const view = render(ConvertPanel, { props: { st: session.state, session, platform } });
    await fireEvent.click(screen.getByRole('button', { name: 'Merge into a FTX-1 file…' }));
    await waitFor(() => expect(session.state.template?.name).toBe('target.bin'));
    await view.rerender({ st: session.state });
    expect(screen.getByText('target.bin')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
    expect(session.state.template).toBeNull();
  });

  it('keeps a template that is no codeplug file out and shows why through the session', async () => {
    const session = ft3185Session();
    const platform = fakePlatform();
    platform.next.push({ name: 'junk.bin', bytes: new Uint8Array([0, 1, 2, 3]) });
    render(ConvertPanel, { props: { st: session.state, session, platform } });
    await fireEvent.click(screen.getByRole('button', { name: 'Merge into a FTX-1 file…' }));
    await waitFor(() => expect(session.state.error).not.toBeNull());
    expect(session.state.error).toContain('junk.bin');
    expect(session.state.template).toBeNull();
  });
});
