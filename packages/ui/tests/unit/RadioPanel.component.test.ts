// @vitest-environment jsdom
// Unit tier: the Radio tab on simulated hosts. Reads use a fake read-only host; the write states use the test-only write host
// (tests/support/writeHost.ts, ADR 0017). No port is opened and no frame is built here.
import type { PortDescription } from 'jayt';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import RadioPanel from '../../src/components/RadioPanel.svelte';
import type { Platform, ReadRequest } from '../../src/platform.js';
import { WRITE_UNAVAILABLE_TEXT } from '../../src/radio.js';
import { createSession } from '../../src/session.js';
import { fakePlatform, ftx1Image } from '../support/samples.js';
import { createWriteHost } from '../support/writeHost.js';
import type { WriteHostOptions } from '../support/writeHost.js';

afterEach(cleanup);

const PORTS: PortDescription[] = [{ name: '/dev/cu.example', kind: 'usb', vid: 4292, pid: 60016, interface: 0 }];

/** A read-only host (the web tool): ports, identify and read; no write member. */
function readOnlyHost(read: (r: ReadRequest) => Promise<{ image: Uint8Array | null; details: Record<string, unknown> }>, ports = PORTS): Platform {
  return {
    ...fakePlatform(),
    radio: {
      async listPorts() {
        return ports;
      },
      async identify() {
        return {};
      },
      async read(request) {
        return read(request);
      },
    },
  };
}

/** The write host of ADR 0017 with one port to choose. */
function writeHostWithPort(options: WriteHostOptions = {}) {
  const host = createWriteHost(options);
  const platform: Platform = { ...host.platform, radio: { ...host.platform.radio!, listPorts: async () => PORTS } };
  return { platform, calls: host.calls };
}

async function findPorts(): Promise<void> {
  await fireEvent.click(screen.getByRole('button', { name: 'Find ports' }));
  await screen.findByRole('option', { name: /\/dev\/cu\.example/ });
}

describe('RadioPanel: reading', () => {
  it('says why when the host cannot offer a radio', () => {
    const session = createSession();
    const platform: Platform = { ...fakePlatform(), radio: { unavailable: 'WebSerial needs a secure page.', ...readOnlyHost(async () => ({ image: null, details: {} })).radio! } };
    render(RadioPanel, { props: { platform, session, onopened: () => undefined } });
    expect(screen.getByRole('alert').textContent).toBe('WebSerial needs a secure page.');
    expect(screen.getByText(/Everything else in this tool works without a radio/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Read' })).toBeNull();
  });

  it('starts with Read disabled until a port is found, and says when there is none', async () => {
    const session = createSession();
    const platform = readOnlyHost(async () => ({ image: null, details: {} }), []);
    render(RadioPanel, { props: { platform, session, onopened: () => undefined } });
    expect((screen.getByRole('button', { name: 'Read' }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(screen.getByRole('button', { name: 'Find ports' }));
    // the write section says its own refusal in an alert too: pick the one about ports
    await waitFor(() =>
      expect(screen.getAllByRole('alert').map((a) => a.textContent)).toContain('No serial port that can be a programming port was found.'),
    );
  });

  it('reads an image, passes the choices on and hands the opened file to the session', async () => {
    const requests: ReadRequest[] = [];
    const session = createSession();
    const onopened = vi.fn();
    const platform = readOnlyHost(async (r) => {
      requests.push(r);
      return { image: ftx1Image(), details: {} };
    });
    render(RadioPanel, { props: { platform, session, onopened } });
    await findPorts();
    expect(screen.getByText('FTX-1', { selector: 'strong' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('checkbox', { name: /Record the exchange/ }));
    const read = screen.getByRole('button', { name: 'Read' }) as HTMLButtonElement;
    expect(read.disabled).toBe(false);
    await fireEvent.click(read);
    await waitFor(() => expect(onopened).toHaveBeenCalledTimes(1));
    expect(requests).toEqual([{ port: '/dev/cu.example', radio: 'ftx1', capture: true }]);
    expect(session.state.source?.name).toBe('ftx1-read.bin');
    expect(await screen.findByRole('button', { name: 'Save image' })).toBeTruthy();
  });

  it('shows the error of a failed read', async () => {
    const session = createSession();
    const onopened = vi.fn();
    const platform = readOnlyHost(async () => {
      throw new Error('port went away');
    });
    render(RadioPanel, { props: { platform, session, onopened } });
    await findPorts();
    await fireEvent.click(screen.getByRole('button', { name: 'Read' }));
    await waitFor(() => expect(screen.getAllByRole('alert').map((a) => a.textContent)).toContain('port went away'));
    expect(onopened).not.toHaveBeenCalled();
  });
});

describe('RadioPanel: the write flow', () => {
  it('CT-3: is refused on a real port: the web host has no write member, so there is nothing to press', () => {
    const session = createSession();
    const platform = readOnlyHost(async () => ({ image: null, details: {} }));
    render(RadioPanel, { props: { platform, session, onopened: () => undefined } });
    expect(screen.getByRole('heading', { name: 'Write an image to the radio' })).toBeTruthy();
    expect(screen.getByRole('alert').textContent).toBe(WRITE_UNAVAILABLE_TEXT);
    expect(screen.queryByRole('button', { name: 'Choose image and show plan…' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Write to radio' })).toBeNull();
  });

  it('offers the write flow, and no refusal text, on a host that has it (the test-only write host)', () => {
    const { platform } = writeHostWithPort();
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    expect(screen.queryByText(WRITE_UNAVAILABLE_TEXT)).toBeNull();
    expect(screen.getByRole('button', { name: 'Choose image and show plan…' })).toBeTruthy();
  });

  it('shows the plan, waits for the backup and the typed name, and ends in a refusal when the build writes nothing', async () => {
    const { platform, calls } = writeHostWithPort({ outcome: 'refused', plan: { liveWritesEnabled: false } });
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    await findPorts();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose image and show plan…' }));
    expect(await screen.findByText('simulated.bin (ftx1_image, 64 bytes)')).toBeTruthy();
    expect(calls.planned).toEqual(['/dev/cu.example']);
    expect(screen.getByText(/Live writes to a radio are not enabled in this build/)).toBeTruthy();
    expect(screen.getByText('read back and compare')).toBeTruthy();

    const write = screen.getByRole('button', { name: 'Write to radio' }) as HTMLButtonElement;
    expect(write.disabled).toBe(true);
    expect(screen.getByText('Still needed: choose the folder for the backup.')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    expect(await screen.findByText('Backup folder: simulated-backup-folder')).toBeTruthy();
    expect(screen.getByText('Still needed: type FTX-1 to confirm.')).toBeTruthy();

    const typed = screen.getByLabelText('Type FTX-1 to confirm') as HTMLInputElement;
    await fireEvent.input(typed, { target: { value: 'ftx1' } });
    expect(write.disabled).toBe(true);
    await fireEvent.input(typed, { target: { value: 'FTX-1' } });
    expect(write.disabled).toBe(false);

    await fireEvent.click(write);
    expect((await screen.findByRole('alert')).textContent).toBe('The write was refused (simulated); nothing was written.');
    expect(calls.written).toEqual([{ planId: 'simulated-plan-1', confirmation: 'FTX-1' }]);
  });

  it('shows a plan the machine refused, with no write button to press', async () => {
    const { platform, calls } = writeHostWithPort({ plan: null });
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    await findPorts();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose image and show plan…' }));
    expect((await screen.findByRole('alert')).textContent).toBe('The plan was refused (simulated): nothing was opened or sent and there is nothing to write.');
    expect(screen.queryByRole('button', { name: 'Write to radio' })).toBeNull();
    expect(calls.written).toEqual([]);
  });

  it('writes with the backup as a download and reports the verified ending', async () => {
    const { platform, calls } = writeHostWithPort({ backup: 'download', outcome: 'verified' });
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    await findPorts();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose image and show plan…' }));
    await screen.findByText('simulated.bin (ftx1_image, 64 bytes)');
    await fireEvent.click(screen.getByRole('button', { name: 'Download backup…' }));
    expect(await screen.findByText('Backup downloaded: simulated-backup.bin')).toBeTruthy();
    await fireEvent.input(screen.getByLabelText('Type FTX-1 to confirm'), { target: { value: 'FTX-1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Write to radio' }));
    expect((await screen.findByRole('status')).textContent).toContain('read-back matches the image');
    expect(calls.backups).toBe(1);
    expect(calls.written).toHaveLength(1);
  });

  it('shows a failed ending as an alert, and a rejected call with its message', async () => {
    const { platform } = writeHostWithPort({ outcome: 'rejection' });
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    await findPorts();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose image and show plan…' }));
    await screen.findByText('simulated.bin (ftx1_image, 64 bytes)');
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    await screen.findByText('Backup folder: simulated-backup-folder');
    await fireEvent.input(screen.getByLabelText('Type FTX-1 to confirm'), { target: { value: 'FTX-1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Write to radio' }));
    expect((await screen.findByRole('alert')).textContent).toContain('simulated rejection: nothing was opened or sent');
  });
});
