// @vitest-environment jsdom
// Integration tier, component flows of the Radio tab: a read of a conformance image through a fake radio host, and the write
// flow states (plan, backup, typed confirmation, writing with progress, verified, failed, refused) through the test-only write
// host of tests/support/writeHost.ts. Everything is simulated: the hosts open no port and send no frame, and no write is
// possible on a real port (the simulated plans of `liveWritesEnabled: false` and the refusing host stand for that).
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { classifyPorts } from 'jayt';
import type { RadioKey } from 'jayt';
import { afterEach, describe, expect, it } from 'vitest';
import type { ProgressAction, ReadCapture, ReadRequest, RadioPlatform } from '../../src/platform.js';
import { WRITE_UNAVAILABLE_TEXT, radioOfPort } from '../../src/radio.js';
import { readBytes } from '../support/conformance.js';
import { fakePlatform } from '../support/samples.js';
import type { FakePlatform } from '../support/samples.js';
import { createWriteHost } from '../support/writeHost.js';
import type { WriteHostOptions } from '../support/writeHost.js';
import { PORTS, mountApp, offeredPorts, textOf } from './componentHarness.js';

afterEach(() => cleanup());

const FTX1 = 'synthetic_ftx1_image_basic.bin';
const FT3185 = 'synthetic_ft3185_image_basic.bin';

/** The port the Radio tab selects first, and the radio it reads from it (the port's own, or the FTX-1 the panel starts with). */
const port0 = offeredPorts()[0] ?? '';
const radio0: RadioKey = radioOfPort(classifyPorts(PORTS), port0)?.radio ?? 'ftx1';
const imageFor = (radio: RadioKey): Uint8Array => readBytes('files', radio === 'ft3185' ? FT3185 : FTX1);
const optionOf = (port: string) => ({ name: (n: string) => n.startsWith(port) });

/** A fake host with a radio that reads the way `read` says; it has no write members (the web tool). */
function readerPlatform(read: RadioPlatform['read'], extra: Partial<RadioPlatform> = {}): FakePlatform {
  const radio: RadioPlatform = {
    async listPorts() {
      return PORTS;
    },
    async identify() {
      return {};
    },
    read,
    ...extra,
  };
  return Object.assign(fakePlatform(), { radio });
}

const progress = (done: number, total: number, phase = 'read'): ProgressAction => ({ type: 'progress', phase, unit: 'blocks', done, total }) as never;

/** Open the Radio tab from the welcome page and list the ports. */
async function openRadioTab(platform: FakePlatform) {
  const session = mountApp(platform);
  await fireEvent.click(screen.getByRole('button', { name: 'Read from a radio…' }));
  await screen.findByRole('heading', { name: 'Read from a radio' });
  await fireEvent.click(screen.getByRole('button', { name: 'Find ports' }));
  await screen.findByRole('option', optionOf(port0));
  return session;
}

const radioTabButton = () => within(screen.getByRole('navigation', { name: 'Views' })).getByRole('button', { name: 'Radio' });
const alertsText = (): string => screen.queryAllByRole('alert').map(textOf).join(' | ');

describe('the sample ports', () => {
  it('have a port the Radio tab offers, and one it does not', () => {
    expect(offeredPorts().length).toBeGreaterThan(0);
    expect(offeredPorts()).not.toContain('/dev/cu.other');
  });
});

describe('radio read', () => {
  it('is not offered by a host without a radio', async () => {
    mountApp(fakePlatform());
    expect(screen.queryByRole('button', { name: 'Read from a radio…' })).toBeNull();
  });

  it('reads an image, opens it by content, and keeps it for saving after the tab switch', async () => {
    const requests: ReadRequest[] = [];
    const p = readerPlatform(async (request) => {
      requests.push(request);
      return { image: imageFor(request.radio), details: {} };
    });
    const session = await openRadioTab(p);
    expect(screen.queryByRole('option', optionOf('/dev/cu.other'))).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Read' }));
    await waitFor(() => expect(session.state.source).not.toBeNull());
    expect(requests).toHaveLength(1);
    expect(requests[0]).toMatchObject({ port: port0, radio: radio0 });
    expect(session.state.source?.name).toBe(`${radio0}-read.bin`);
    expect(session.state.source?.detected?.format).toBe(radio0 === 'ft3185' ? 'ft3185_image' : 'ftx1_image');
    // the App moves to the Overview of the image it read
    expect(await screen.findByRole('heading', { name: 'Check' })).toBeTruthy();
    expect(within(screen.getByRole('navigation', { name: 'Views' })).getByRole('button', { name: 'Overview' }).getAttribute('aria-current')).toBe('page');

    await fireEvent.click(radioTabButton());
    await fireEvent.click(await screen.findByRole('button', { name: 'Save image' }));
    await waitFor(() => expect(p.saved).toHaveLength(1));
    expect(p.saved[0]?.name).toBe(`${radio0}-read.bin`);
    expect(p.saved[0]?.data).toEqual(imageFor(radio0));
  });

  it('shows the progress while the read runs, and the Read button waits', async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    const p = readerPlatform(async (request, onProgress) => {
      onProgress(progress(1, 4));
      await gate;
      return { image: imageFor(request.radio), details: {} };
    });
    const session = await openRadioTab(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Read' }));

    await screen.findByRole('group', { name: 'Progress' });
    expect(await screen.findByText('read: 1 of 4 blocks')).toBeTruthy();
    expect(screen.getAllByText('25 %').length).toBeGreaterThan(0);
    expect((screen.getByRole('button', { name: 'Read' }) as HTMLButtonElement).disabled).toBe(true);

    release();
    await waitFor(() => expect(session.state.source).not.toBeNull());
  });

  it('shows the error of a read that failed and stays on the Radio tab', async () => {
    const p = readerPlatform(async () => {
      throw new Error('simulated read failure');
    });
    const session = await openRadioTab(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Read' }));
    await waitFor(() => expect(alertsText()).toContain('simulated read failure'));
    expect(session.state.source).toBeNull();
    expect(screen.getByRole('heading', { name: 'Read from a radio' })).toBeTruthy();
  });

  it('says so when no port is found', async () => {
    const p = readerPlatform(async () => ({ image: null, details: {} }), { listPorts: async () => [] });
    mountApp(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Read from a radio…' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Find ports' }));
    expect(await screen.findByText('No serial port that can be a programming port was found.')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Read' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('gives the reason when the host cannot offer a radio, and offers no read', async () => {
    const p = readerPlatform(async () => ({ image: null, details: {} }), { unavailable: 'No WebSerial in this browser (simulated).' });
    mountApp(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Read from a radio…' }));
    expect(await screen.findByText('No WebSerial in this browser (simulated).')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Read' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Find ports' })).toBeNull();
  });

  it('lets a host with a port dialog choose the port', async () => {
    const p = readerPlatform(async (request) => ({ image: imageFor(request.radio), details: {} }), {
      choosePort: async () => PORTS[0]!,
      listPorts: async () => [],
    });
    mountApp(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Read from a radio…' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Choose port…' }));
    expect(await screen.findByText((content) => content.startsWith(`${port0}:`))).toBeTruthy();
    // the port list follows the note once the refresh has finished
    expect(await screen.findByRole('option', optionOf(port0))).toBeTruthy();
  });

  it.skipIf(radio0 !== 'ftx1')('identifies an FTX-1 and shows what it answered, or the error', async () => {
    const line = 'FTX-1 (Optima) — firmware V01-10 — simulated';
    let answer: () => Promise<Record<string, unknown>> = async () => ({ display: line });
    const p = readerPlatform(async () => ({ image: null, details: {} }), { identify: () => answer() });
    await openRadioTab(p);
    await fireEvent.click(screen.getByRole('button', { name: 'Identify' }));
    expect(await screen.findByText(line)).toBeTruthy();

    answer = async () => {
      throw new Error('identify aborted (simulated timeout)');
    };
    await fireEvent.click(screen.getByRole('button', { name: 'Identify' }));
    await waitFor(() => expect(alertsText()).toContain('identify aborted (simulated timeout)'));
    expect(screen.queryByText(line)).toBeNull();
  });

  it('records the exchange when asked, and saves the recording from the Radio tab afterwards', async () => {
    const requests: ReadRequest[] = [];
    const recording: ReadCapture = { kind: 'document', name: 'recording.json', text: '{"made":"up"}' };
    const p = readerPlatform(async (request, _onProgress, onCapture) => {
      requests.push(request);
      if (request.capture) onCapture?.(recording);
      return { image: imageFor(request.radio), details: {} };
    });
    const session = await openRadioTab(p);
    await fireEvent.click(screen.getByRole('checkbox', { name: /Record the exchange/ }));
    await fireEvent.click(screen.getByRole('button', { name: 'Read' }));
    await waitFor(() => expect(session.state.source).not.toBeNull());
    expect(requests[0]?.capture).toBe(true);

    await fireEvent.click(radioTabButton());
    await fireEvent.click(await screen.findByRole('button', { name: 'Save recording' }));
    await waitFor(() => expect(p.saved).toHaveLength(1));
    expect(p.saved[0]).toMatchObject({ name: 'recording.json', data: '{"made":"up"}' });
    expect(await screen.findByText(/The recording was saved\./)).toBeTruthy();
  });
});

describe('the write flow', () => {
  /** A write host with the sample ports, mounted on the Radio tab. */
  async function openWrite(options: WriteHostOptions = {}) {
    const host = createWriteHost(options);
    host.platform.radio!.listPorts = async () => PORTS;
    const session = await openRadioTab(host.platform);
    return { host, session };
  }
  const writeButton = () => screen.getByRole('button', { name: 'Write to radio' }) as HTMLButtonElement;
  const typeConfirmation = (text: string) => fireEvent.input(screen.getByLabelText('Type FTX-1 to confirm'), { target: { value: text } });

  async function plan() {
    await fireEvent.click(screen.getByRole('button', { name: 'Choose image and show plan…' }));
    await screen.findByLabelText('Type FTX-1 to confirm');
  }

  it('offers the plan first and sends nothing while it is shown', async () => {
    const { host } = await openWrite();
    expect(screen.getByRole('heading', { name: 'Write an image to the radio' })).toBeTruthy();
    expect(screen.queryByLabelText('Type FTX-1 to confirm')).toBeNull();
    await plan();
    expect(host.calls.planned).toEqual([port0]);
    expect(screen.getByText('write the planned blocks')).toBeTruthy();
    expect(writeButton().disabled).toBe(true);
    expect(host.calls.written).toEqual([]);
    expect(host.calls.backups).toBe(0);
  });

  it('writes only with the backup folder and the exact typed name, then shows it verified', async () => {
    const { host } = await openWrite();
    await plan();

    await typeConfirmation('FTX-1');
    expect(writeButton().disabled).toBe(true); // no backup yet
    expect(screen.getByText('Still needed: choose the folder for the backup.')).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    expect(await screen.findByText('Backup folder: simulated-backup-folder')).toBeTruthy();

    for (const wrong of ['ftx-1', 'FTX-1 ', ' FTX-1', '']) {
      await typeConfirmation(wrong);
      expect(writeButton().disabled, JSON.stringify(wrong)).toBe(true);
    }
    await typeConfirmation('FTX-1');
    expect(writeButton().disabled).toBe(false);
    await fireEvent.click(writeButton());

    expect(await screen.findByText(/read-back matches/)).toBeTruthy();
    expect(screen.getByText('Frames: 4.')).toBeTruthy();
    expect(host.calls.written).toEqual([{ planId: 'simulated-plan-1', confirmation: 'FTX-1' }]);
    expect(host.calls.backups).toBe(1);
  });

  it('shows the progress while writing and locks the confirmation', async () => {
    const { host } = await openWrite();
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    const write = host.platform.radio!.write!.bind(host.platform.radio);
    host.platform.radio!.write = async (request, onProgress) => {
      onProgress(progress(1, 4, 'write'));
      await gate;
      return write(request, onProgress);
    };
    await plan();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    await screen.findByText('Backup folder: simulated-backup-folder');
    await typeConfirmation('FTX-1');
    await fireEvent.click(writeButton());

    await screen.findByRole('group', { name: 'Write progress' });
    expect(await screen.findByText('write: 1 of 4 blocks 25 %')).toBeTruthy();
    expect(screen.getAllByText('25 %').length).toBeGreaterThan(0);
    expect((screen.getByLabelText('Type FTX-1 to confirm') as HTMLInputElement).disabled).toBe(true);

    release();
    expect(await screen.findByText(/read-back matches/)).toBeTruthy();
    expect(screen.queryByRole('group', { name: 'Write progress' })).toBeNull();
  });

  it('provides the backup as a download on a host without a folder dialog', async () => {
    const { host } = await openWrite({ backup: 'download' });
    expect((screen.getByRole('button', { name: 'Download backup…' }) as HTMLButtonElement).disabled).toBe(true); // no plan yet
    expect(screen.queryByRole('button', { name: 'Choose backup folder…' })).toBeNull();
    await plan();
    await fireEvent.click(screen.getByRole('button', { name: 'Download backup…' }));
    expect(await screen.findByText('Backup downloaded: simulated-backup.bin')).toBeTruthy();
    await typeConfirmation('FTX-1');
    await fireEvent.click(writeButton());
    expect(await screen.findByText(/read-back matches/)).toBeTruthy();
    expect(host.calls.backups).toBe(1);
    expect(host.calls.written).toHaveLength(1);
  });

  it('does not write when the backup download fails or is cancelled', async () => {
    const failing = await openWrite({ backup: 'download', backupError: 'simulated download failure' });
    await plan();
    await fireEvent.click(screen.getByRole('button', { name: 'Download backup…' }));
    await waitFor(() => expect(alertsText()).toContain('simulated download failure'));
    await typeConfirmation('FTX-1');
    expect(writeButton().disabled).toBe(true);
    expect(failing.host.calls.written).toEqual([]);
    cleanup();

    const cancelled = await openWrite({ cancelBackup: true });
    await plan();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    await typeConfirmation('FTX-1');
    expect(writeButton().disabled).toBe(true);
    expect(screen.getByText('Still needed: choose the folder for the backup.')).toBeTruthy();
    expect(cancelled.host.calls.written).toEqual([]);
  });

  it.each([
    ['written_different', 'read-back differs'],
    ['aborted', 'half written'],
    ['rejection', 'simulated rejection'],
  ] as const)('shows the ending %s as a failure', async (outcome, text) => {
    await openWrite({ outcome });
    await plan();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    await screen.findByText('Backup folder: simulated-backup-folder');
    await typeConfirmation('FTX-1');
    await fireEvent.click(writeButton());
    await waitFor(() => expect(alertsText()).toContain(text));
    // a plan is single use: the write button is gone until the user plans again
    expect(screen.queryByRole('button', { name: 'Write to radio' })).toBeNull();
    expect(screen.queryByText(/read-back matches/)).toBeNull();
  });

  it('shows a refusal of the host as refused, with nothing written', async () => {
    await openWrite({ outcome: 'refused' });
    await plan();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    await screen.findByText('Backup folder: simulated-backup-folder');
    await typeConfirmation('FTX-1');
    await fireEvent.click(writeButton());
    await waitFor(() => expect(alertsText()).toContain('nothing was written'));
    expect(screen.queryByText(/read-back matches/)).toBeNull();
  });

  it('on a real port (live writes not enabled) says so before the write, and the write ends refused', async () => {
    const { host } = await openWrite({ plan: { liveWritesEnabled: false }, outcome: 'refused' });
    await plan();
    expect(screen.getByText(/Live writes to a radio are not enabled in this build/)).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Choose backup folder…' }));
    await screen.findByText('Backup folder: simulated-backup-folder');
    await typeConfirmation('FTX-1');
    await fireEvent.click(writeButton());
    await waitFor(() => expect(alertsText()).toContain('nothing was written'));
    expect(screen.queryByText(/read-back matches/)).toBeNull();
    expect(host.calls.written).toHaveLength(1); // only the refusing host saw the request; no real port exists in this test
  });

  it('shows a plan the machine refused as refused, with no way to write it', async () => {
    const { host } = await openWrite({ plan: null });
    await fireEvent.click(screen.getByRole('button', { name: 'Choose image and show plan…' }));
    await waitFor(() => expect(alertsText()).toContain('The plan was refused'));
    expect(screen.queryByRole('button', { name: 'Write to radio' })).toBeNull();
    expect(screen.queryByLabelText('Type FTX-1 to confirm')).toBeNull();
    expect(host.calls.written).toEqual([]);
  });

  it('shows the web tool the refused state instead of a write section', async () => {
    const p = readerPlatform(async () => ({ image: null, details: {} }));
    await openRadioTab(p);
    expect(screen.getByRole('heading', { name: 'Write an image to the radio' })).toBeTruthy();
    expect(textOf(screen.getByRole('alert'))).toBe(WRITE_UNAVAILABLE_TEXT);
    expect(screen.queryByRole('button', { name: 'Choose image and show plan…' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Write to radio' })).toBeNull();
  });
});
