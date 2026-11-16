// Unit tier: the web radio has no write path. Its object has no write, planWrite, chooseBackupDir or downloadBackup member
// (so `hasWriteFlow` is false and the panel shows the refused state), and it refuses a machine whose path is not `read`.
import { JaytError } from 'jayt';
import type * as JaytModule from 'jayt';
import { describe, expect, it, vi } from 'vitest';
import { hasWriteFlow, writeUnavailableState } from '@jayt/ui/logic';
import type { Platform } from '@jayt/ui';
import { createWebRadio } from '../../src/webRadio.ts';
import { MockSerial, MockSerialPort } from '../support/mockSerial.ts';

const freed = vi.hoisted(() => ({ count: 0 }));

// a stand-in machine of the write path: the web radio must refuse it before it opens a port
vi.mock('jayt', async (importOriginal) => ({
  ...(await importOriginal<typeof JaytModule>()),
  Ftx1Identify: class {
    readonly path = 'write';
    readonly radio = 'ftx1';
    readonly openBaud = 38400;
    free(): void {
      freed.count += 1;
    }
  },
}));

const noWriteMembers = ['write', 'planWrite', 'chooseBackupDir', 'downloadBackup'];

describe('the web radio host has no write member', () => {
  const serial = new MockSerial([new MockSerialPort({ usbVendorId: 0x10c4, usbProductId: 0xea70 })]);
  const radio = createWebRadio(() => ({ navigator: { serial } }));

  it('has none of the write members, as a property or on the prototype', () => {
    for (const name of noWriteMembers) {
      expect(name in radio, name).toBe(false);
      expect((radio as unknown as Record<string, unknown>)[name], name).toBeUndefined();
    }
    expect(Object.keys(radio).filter((k) => /write|backup/i.test(k))).toEqual([]);
    expect(Object.getOwnPropertyNames(radio).filter((k) => /write|backup/i.test(k))).toEqual([]);
  });

  it('is a host the UI turns into the refused state, not into a write flow', () => {
    const platform: Platform = {
      name: 'web',
      openFile: async () => null,
      saveBytes: async () => true,
      saveText: async () => true,
      radio,
    };
    expect(hasWriteFlow(platform)).toBe(false);
    const state = writeUnavailableState(platform);
    expect(state).toMatchObject({ kind: 'refused', plan: null });
    expect(state && 'message' in state ? state.message : '').toMatch(/not available in the web tool.*Nothing was opened or sent/s);
  });

  it('still throws a refused JaytError for a machine whose path is not read, before any port is opened', async () => {
    const port = new MockSerialPort({ usbVendorId: 0x10c4, usbProductId: 0xea70 });
    const r = createWebRadio(() => ({ navigator: { serial: new MockSerial([port]) } }));
    await r.choosePort!();
    // the identify machine is replaced by a stand-in whose path is `write` (see vi.mock above)
    const error = await r.identify('web-serial-1', 'ftx1').catch((e: unknown) => e);
    expect(error).toBeInstanceOf(JaytError);
    expect((error as JaytError).kind).toBe('refused');
    expect(freed.count).toBe(1);
    expect(port.opens).toEqual([]);
    expect(port.written).toEqual([]);
  });
});
