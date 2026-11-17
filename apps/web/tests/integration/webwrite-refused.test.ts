// Integration tier: the production web platform (the browser platform and `createWebRadio`, no injected host) with a mocked
// WebSerial port chosen in the dialog. Whatever port the user picks, the write section ends in the refused state: the message
// says writing is not available in the web tool and that nothing was opened or sent, and the mock port saw no open and no byte.
// RadioPanel.svelte renders that state with role="alert" (checked in its source: there is no DOM library, see
// packages/ui/tests/e2e/README.md).
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import type { Platform } from '@jayt/ui';
import { chooseBackupFolder, chosenPort, downloadBackupFile, hasWriteFlow, planImageWrite, writeToRadio, writeUnavailableState } from '@jayt/ui/logic';
import { createBrowserPlatform } from '../../../../packages/ui/src/browserPlatform.ts';
import { createWebRadio } from '../../src/webRadio.ts';
import { MockSerial, MockSerialPort } from '../support/mockSerial.ts';

const here = path.dirname(fileURLToPath(import.meta.url));
const panel = readFileSync(path.join(here, '../../../../packages/ui/src/components/RadioPanel.svelte'), 'utf-8');

const ports: [string, { usbVendorId: number; usbProductId: number }][] = [
  ['an FTX-1 port', { usbVendorId: 0x10c4, usbProductId: 0xea70 }],
  ['an FT-3185 port', { usbVendorId: 0x26aa, usbProductId: 0x002d }],
];

describe('every mocked WebSerial port on the production web platform ends in refused', () => {
  it.each(ports)('%s: refused state, the message, nothing opened, zero bytes written', async (_name, ids) => {
    const port = new MockSerialPort(ids);
    const platform: Platform = { ...createBrowserPlatform(), radio: createWebRadio(() => ({ navigator: { serial: new MockSerial([port]) } })) };

    const chosen = await chosenPort(platform);
    expect(chosen.ok && chosen.value?.name).toBeTruthy();

    expect(hasWriteFlow(platform)).toBe(false);
    const state = writeUnavailableState(platform);
    expect(state?.kind).toBe('refused');
    const message = state?.kind === 'refused' ? state.message : '';
    expect(message).toMatch(/not available in the web tool/);
    expect(message).toMatch(/nothing was opened or sent/i);

    // every step of the write flow is refused by the host's lack of it, before anything reaches the port
    const name = chosen.ok && chosen.value ? chosen.value.name : '';
    expect((await planImageWrite(platform, name)).ok).toBe(false);
    expect((await chooseBackupFolder(platform)).ok).toBe(false);
    expect((await downloadBackupFile(platform, { planId: 'x', status: 'dry_run' } as never)).ok).toBe(false);
    expect((await writeToRadio(platform, { planId: 'x', status: 'dry_run', confirmation: 'FTX-1' } as never, 'FTX-1')).ok).toBe(false);

    expect(port.opens).toEqual([]);
    expect(port.written).toEqual([]);
    expect(port.signals).toEqual([]);
  });

  it('is shown by the panel as a state with role="alert", not as a hidden button', () => {
    const block = panel.slice(panel.indexOf('{:else if unavailableWrite'));
    expect(block).toMatch(/^\{:else if unavailableWrite\?\.kind === 'refused'\}[\s\S]*?role="alert"[\s\S]*?unavailableWrite\.message/);
    expect(panel).not.toMatch(/\{#if\s+writeFlow\s*&&[^}]*unavailable/);
  });
});
