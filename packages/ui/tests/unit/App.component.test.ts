// @vitest-environment jsdom
// Unit tier: the whole application shell: welcome page, tabs, errors, opening through the platform.
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import App from '../../src/App.svelte';
import { createSession } from '../../src/session.js';
import { fakePlatform, ftx1Image } from '../support/samples.js';
import { createWriteHost } from '../support/writeHost.js';
import { ft3185Session } from './component-support.js';

afterEach(cleanup);

describe('App', () => {
  it('shows the welcome page with no file open, and no tabs', () => {
    render(App, { props: { platform: fakePlatform(), session: createSession() } });
    expect(screen.getByRole('heading', { level: 1, name: 'jayt' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Open a file…' })).toBeTruthy();
    expect(screen.queryByRole('navigation', { name: 'Views' })).toBeNull();
    // the web viewer has no radio
    expect(screen.queryByRole('button', { name: 'Read from a radio…' })).toBeNull();
  });

  it('opens a file through the platform and shows the overview', async () => {
    const platform = fakePlatform();
    platform.next.push({ name: 'opened.bin', bytes: ftx1Image() });
    const session = createSession();
    render(App, { props: { platform, session } });
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    expect(await screen.findByRole('navigation', { name: 'Views' })).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Check' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Overview' }).getAttribute('aria-current')).toBe('page');
  });

  it('stays on the welcome page when the user cancels the file dialog', async () => {
    render(App, { props: { platform: fakePlatform(), session: createSession() } });
    await fireEvent.click(screen.getByRole('button', { name: 'Open a file…' }));
    expect(screen.getByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
  });

  it('switches between the views of an open file', async () => {
    const session = ft3185Session();
    render(App, { props: { platform: fakePlatform(), session } });
    const tabs = ['Overview', 'Channels', 'Settings', 'Bytes', 'Compare', 'Export / import', 'Convert'];
    for (const name of tabs) expect((screen.getByRole('button', { name }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByRole('button', { name: 'Radio' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Channels' }));
    expect(screen.getByRole('heading', { name: 'Channels' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    expect(screen.getByRole('heading', { name: 'Settings' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Bytes' }));
    expect(screen.getByRole('heading', { name: 'Bytes' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Compare' }));
    expect(screen.getByRole('heading', { name: 'Compare' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Export / import' }));
    expect(screen.getByRole('heading', { name: 'Export the document' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Convert' }));
    expect(screen.getByRole('heading', { name: 'Convert to the other radio' })).toBeTruthy();
  });

  it('shows the error of a file it cannot open and dismisses it', async () => {
    const session = createSession();
    render(App, { props: { platform: fakePlatform(), session } });
    session.open('bad.bin', new Uint8Array([0, 1, 2, 3]));
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('bad.bin');
    await fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('closes the views when the file is closed', async () => {
    const session = ft3185Session();
    render(App, { props: { platform: fakePlatform(), session } });
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(await screen.findByRole('heading', { name: 'Open a codeplug file' })).toBeTruthy();
  });

  it('offers the Radio tab on a host with a radio, also before a file is open', async () => {
    const { platform } = createWriteHost();
    render(App, { props: { platform, session: createSession() } });
    await fireEvent.click(screen.getByRole('button', { name: 'Read from a radio…' }));
    expect(await screen.findByRole('heading', { name: 'Read from a radio' })).toBeTruthy();
    const radio = screen.getByRole('button', { name: 'Radio' });
    expect(radio.getAttribute('aria-current')).toBe('page');
    expect((screen.getByRole('button', { name: 'Overview' }) as HTMLButtonElement).disabled).toBe(true);
  });
});
