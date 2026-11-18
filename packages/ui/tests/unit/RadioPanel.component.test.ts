// @vitest-environment jsdom
// Unit tier: the Radio tab on simulated hosts. Reads use a fake read-only host; the write states use the test-only write host
// (tests/support/writeHost.ts, ADR 0017). No port is opened and no frame is built here.
import type { PortDescription } from 'jayt';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import RadioPanel from '../../src/components/RadioPanel.svelte';
import type { Platform, ReadRequest } from '../../src/platform.js';
import type * as RadioApi from '../../src/radio.js';
import { WRITE_UNAVAILABLE_TEXT } from '../../src/radio.js';
import { createSession } from '../../src/session.js';
import { fakePlatform, ftx1Image } from '../support/samples.js';
import { createWriteHost } from '../support/writeHost.js';
import type { WriteHostOptions } from '../support/writeHost.js';

// The plan and EX key helpers of radio.ts are stubbed to the radio-api contract (so this file passes with or without them), and
// readIntoSession is wrapped to record the options the panel hands it; the stubbed data are made up.
const stub = vi.hoisted(() => {
  const plans = [
    { id: 'rt', label: 'Whole image (RT)', meaning: 'Reads the whole image.' },
    { id: 'adms', label: 'ADMS channels', meaning: 'Reads the channel blocks only.' },
    { id: 'none', label: 'No image', meaning: 'Reads no image.' },
  ] as const;
  const keys = [
    { key: 'EX0101', name: 'Alpha level' },
    { key: 'EX0102', name: 'Bravo tone' },
    { key: 'EX0203', name: 'Charlie mode' },
    ...Array.from({ length: 57 }, (_, i) => ({ key: `ZK${String(i).padStart(3, '0')}`, name: `Filler ${i}` })),
  ];
  return { plans, keys, options: [] as Record<string, unknown>[] };
});
vi.mock('../../src/radio.js', async (orig) => {
  const real = await orig<typeof RadioApi>();
  return {
    ...real,
    READ_PLANS: stub.plans,
    readPlanInfo: (id: string) => stub.plans.find((p) => p.id === id)!,
    exKeyChoices: (radio: string) => (radio === 'ftx1' ? stub.keys : []),
    filterExKeys: (choices: { key: string; name: string }[], filter: string) => {
      const f = filter.trim().toLowerCase();
      return f === '' ? choices : choices.filter((c) => c.key.toLowerCase().includes(f) || c.name.toLowerCase().includes(f));
    },
    readIntoSession: (...args: unknown[]) => {
      stub.options.push({ ...((args[5] as Record<string, unknown> | undefined) ?? {}) });
      return (real.readIntoSession as (...a: unknown[]) => unknown)(...args);
    },
  };
});

afterEach(() => {
  cleanup();
  stub.options.length = 0;
});

const PORTS: PortDescription[] = [{ name: '/dev/cu.example', kind: 'usb', vid: 4292, pid: 60016, interface: 0 }];
// an FT-3185 programming port (usb ids of its protocol dictionary)
const CLONE_PORT: PortDescription = { name: '/dev/cu.clone', kind: 'usb', vid: 9898, pid: 45 };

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

/** Render with a read host that records its requests; ports found. */
async function panelWithPorts(ports = PORTS) {
  const requests: ReadRequest[] = [];
  const platform = readOnlyHost(async (r) => {
    requests.push(r);
    return { image: ftx1Image(), details: {} };
  }, ports);
  render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
  await fireEvent.click(screen.getByRole('button', { name: 'Find ports' }));
  await screen.findByRole('option', { name: new RegExp(ports[0]!.name.replace(/\./g, '\\.')) });
  return requests;
}

const plan = (name: string) => screen.getByRole('radio', { name }) as HTMLInputElement;
const box = (name: string) => screen.getByRole('checkbox', { name }) as HTMLInputElement;
const filterBox = () => screen.getByLabelText('EX key filter') as HTMLInputElement;
const readButton = () => screen.getByRole('button', { name: 'Read' }) as HTMLButtonElement;

describe('RadioPanel: the read plan', () => {
  it('offers three plans for the FTX-1, Whole image (RT) chosen, each with its meaning', async () => {
    await panelWithPorts();
    expect(screen.getByRole('radiogroup', { name: 'Read plan' })).toBeTruthy();
    expect(screen.getAllByRole('radio')).toHaveLength(3);
    expect(plan('Whole image (RT)').checked).toBe(true);
    expect(plan('ADMS channels').checked).toBe(false);
    expect(plan('No image').checked).toBe(false);
    expect(screen.getByText(/Reads the whole image\./)).toBeTruthy();
    expect(screen.queryByText(/No recorded transcript covers/)).toBeNull();
  });

  it('shows the notice for ADMS channels and the meaning of the plan chosen', async () => {
    await panelWithPorts();
    await fireEvent.click(plan('ADMS channels'));
    expect(screen.getByText(/No recorded transcript covers the ADMS channels plan yet/)).toBeTruthy();
    expect(screen.getByText(/Reads the channel blocks only\./)).toBeTruthy();
    expect(screen.queryByText(/Reads the whole image\./)).toBeNull();
    await fireEvent.click(plan('No image'));
    expect(screen.queryByText(/No recorded transcript covers/)).toBeNull();
    expect(screen.getByText(/Reads no image\./)).toBeTruthy();
  });

  it('is absent for the FT-3185', async () => {
    await panelWithPorts([CLONE_PORT]);
    expect(screen.getByText('FT-3185', { selector: 'strong' })).toBeTruthy();
    expect(screen.queryByRole('radiogroup', { name: 'Read plan' })).toBeNull();
    expect(screen.queryByRole('radio')).toBeNull();
  });

  it('sends the default request for Whole image (RT), and the plan otherwise', async () => {
    const requests = await panelWithPorts();
    await fireEvent.click(readButton());
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(requests[0]).toMatchObject({ port: '/dev/cu.example', radio: 'ftx1' });
    expect(requests[0]).not.toHaveProperty('plan');
    expect(requests[0]).not.toHaveProperty('exKeys');
    expect(stub.options[0]).not.toHaveProperty('plan');
    expect(stub.options[0]).not.toHaveProperty('exKeys');

    await fireEvent.click(plan('ADMS channels'));
    await fireEvent.click(readButton());
    await waitFor(() => expect(stub.options).toHaveLength(2));
    expect(stub.options[1]).toMatchObject({ plan: 'adms' });

    await fireEvent.click(plan('No image'));
    await fireEvent.click(readButton());
    await waitFor(() => expect(stub.options).toHaveLength(3));
    expect(stub.options[2]).toMatchObject({ plan: 'none' });
  });

  it('hints that nothing will be read for No image without an EX key or an extra read, and still sends the request', async () => {
    await panelWithPorts();
    expect(screen.queryByText(/Nothing will be read/)).toBeNull();
    await fireEvent.click(plan('No image'));
    expect(screen.getByText(/Nothing will be read/)).toBeTruthy();
    await fireEvent.click(box('EX0101 Alpha level'));
    expect(screen.queryByText(/Nothing will be read/)).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(screen.getByText(/Nothing will be read/)).toBeTruthy();
    await fireEvent.click(readButton());
    await waitFor(() => expect(stub.options).toHaveLength(1));
    expect(stub.options[0]).toMatchObject({ plan: 'none' });
  });

  it('is disabled without a port', () => {
    render(RadioPanel, {
      props: { platform: readOnlyHost(async () => ({ image: null, details: {} }), []), session: createSession(), onopened: () => undefined },
    });
    for (const r of screen.getAllByRole('radio')) expect((r as HTMLInputElement).disabled).toBe(true);
  });

  it('is disabled while a read runs', async () => {
    let release: () => void = () => undefined;
    const platform = readOnlyHost(
      () =>
        new Promise((resolve) => {
          release = () => resolve({ image: ftx1Image(), details: {} });
        }),
    );
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    await findPorts();
    await fireEvent.click(readButton());
    await waitFor(() => expect(plan('ADMS channels').disabled).toBe(true));
    expect(filterBox().disabled).toBe(true);
    expect(box('EX0101 Alpha level').disabled).toBe(true);
    release();
    await waitFor(() => expect(plan('ADMS channels').disabled).toBe(false));
  });

  it('shows a refusal of the read as an alert', async () => {
    const platform = readOnlyHost(async () => {
      throw new Error('plan refused');
    });
    render(RadioPanel, { props: { platform, session: createSession(), onopened: () => undefined } });
    await findPorts();
    await fireEvent.click(plan('No image'));
    await fireEvent.click(readButton());
    await waitFor(() => expect(screen.getAllByRole('alert').map((a) => a.textContent)).toContain('plan refused'));
  });

  it('drops the chosen plan and the EX keys when the FT-3185 is shown, and a later Read sends the default', async () => {
    const requests = await panelWithPorts([...PORTS, CLONE_PORT]);
    await fireEvent.click(plan('No image'));
    await fireEvent.click(box('EX0101 Alpha level'));
    await fireEvent.change(screen.getByLabelText('Port'), { target: { value: '/dev/cu.clone' } });
    await waitFor(() => expect(screen.queryByRole('radiogroup', { name: 'Read plan' })).toBeNull());
    await fireEvent.click(readButton());
    await waitFor(() => expect(stub.options).toHaveLength(1));
    expect(stub.options[0]).not.toHaveProperty('plan');
    expect(stub.options[0]).not.toHaveProperty('exKeys');
    await fireEvent.change(screen.getByLabelText('Port'), { target: { value: '/dev/cu.example' } });
    expect(plan('Whole image (RT)').checked).toBe(true);
    expect(screen.getByText('0 selected')).toBeTruthy();
    expect(requests.length).toBeLessThanOrEqual(1);
  });
});

describe('RadioPanel: the EX key picker', () => {
  it('lists the keys with their names and filters by key and by name', async () => {
    await panelWithPorts();
    expect(screen.getByRole('group', { name: 'EX keys' })).toBeTruthy();
    expect(box('EX0102 Bravo tone')).toBeTruthy();
    await fireEvent.input(filterBox(), { target: { value: 'ex02' } });
    expect(screen.getAllByRole('checkbox', { name: /^EX/ })).toHaveLength(1);
    expect(box('EX0203 Charlie mode')).toBeTruthy();
    await fireEvent.input(filterBox(), { target: { value: 'BRAVO' } });
    expect(box('EX0102 Bravo tone')).toBeTruthy();
    expect(screen.queryByRole('checkbox', { name: 'EX0203 Charlie mode' })).toBeNull();
  });

  it('counts the selection, keeps it across filter changes and empties it with Clear', async () => {
    await panelWithPorts();
    expect(screen.getByText('0 selected')).toBeTruthy();
    await fireEvent.click(box('EX0101 Alpha level'));
    await fireEvent.click(box('EX0102 Bravo tone'));
    expect(screen.getByText('2 selected')).toBeTruthy();
    await fireEvent.click(box('EX0102 Bravo tone'));
    expect(screen.getByText('1 selected')).toBeTruthy();
    await fireEvent.input(filterBox(), { target: { value: 'charlie' } });
    expect(screen.queryByRole('checkbox', { name: 'EX0101 Alpha level' })).toBeNull();
    expect(screen.getByText('1 selected')).toBeTruthy();
    await fireEvent.input(filterBox(), { target: { value: '' } });
    expect(box('EX0101 Alpha level').checked).toBe(true);
    await fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(screen.getByText('0 selected')).toBeTruthy();
    expect(box('EX0101 Alpha level').checked).toBe(false);
  });

  it('shows a cap line for a long list and removes it when the filter refines the list', async () => {
    await panelWithPorts();
    // 60 keys in all, 50 shown
    expect(screen.getAllByRole('checkbox', { name: /^(EX|ZK)/ })).toHaveLength(50);
    expect(screen.getByText('10 more, refine the filter')).toBeTruthy();
    await fireEvent.input(filterBox(), { target: { value: 'filler' } });
    expect(screen.getByText('7 more, refine the filter')).toBeTruthy();
    await fireEvent.input(filterBox(), { target: { value: 'alpha' } });
    expect(screen.queryByText(/more, refine the filter/)).toBeNull();
  });

  it('sends the selected keys in selection order, and none when nothing is selected', async () => {
    await panelWithPorts();
    await fireEvent.click(box('EX0203 Charlie mode'));
    await fireEvent.click(box('EX0101 Alpha level'));
    await fireEvent.click(readButton());
    await waitFor(() => expect(stub.options).toHaveLength(1));
    expect(stub.options[0]?.exKeys).toEqual(['EX0203', 'EX0101']);
    expect(stub.options[0]).not.toHaveProperty('plan');
    await fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    await fireEvent.click(readButton());
    await waitFor(() => expect(stub.options).toHaveLength(2));
    expect(stub.options[1]).not.toHaveProperty('exKeys');
  });

  it('is disabled without a port', () => {
    render(RadioPanel, {
      props: { platform: readOnlyHost(async () => ({ image: null, details: {} }), []), session: createSession(), onopened: () => undefined },
    });
    expect(filterBox().disabled).toBe(true);
    expect(box('EX0101 Alpha level').disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Clear' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('is absent for the FT-3185', async () => {
    await panelWithPorts([CLONE_PORT]);
    expect(screen.queryByRole('group', { name: 'EX keys' })).toBeNull();
    expect(screen.queryByLabelText('EX key filter')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Clear' })).toBeNull();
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
