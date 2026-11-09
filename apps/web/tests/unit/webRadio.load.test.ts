// Unit tier: the module and the radio touch nothing of the browser until the user acts (SPEC R18: no auto-connect, nothing at
// page load), and the web radio refuses to run any machine whose gate path is not `read`.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MockSerialPort } from '../support/mockSerial.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  vi.doUnmock('jayt');
  vi.resetModules();
});

describe('nothing at load', () => {
  it('importing the module and creating the radio do not touch navigator.serial', async () => {
    const touched: string[] = [];
    const navigator = new Proxy(
      {},
      {
        get(_t, key) {
          touched.push(String(key));
          return undefined;
        },
        has(_t, key) {
          touched.push(String(key));
          return false;
        },
      },
    );
    vi.stubGlobal('navigator', navigator);
    vi.resetModules();
    const { createWebRadio } = await import('../../src/webRadio.ts');
    createWebRadio();
    expect(touched).toEqual([]);
    // only when something asks
    void createWebRadio().unavailable;
    expect(touched).toContain('serial');
  });

  it('the entry point of the page asks for no port', async () => {
    const { readFileSync } = await import('node:fs');
    const main = readFileSync(new URL('../../src/main.ts', import.meta.url), 'utf-8').replace(/^\/\/.*$/gm, '');
    expect(main).not.toMatch(/requestPort|getPorts|navigator\.serial/);
  });
});

describe('a machine of the write path', () => {
  it('is refused before anything is opened', async () => {
    vi.resetModules();
    vi.doMock('jayt', async (original) => {
      const real = await original<Record<string, unknown>>();
      class FakeWrite {
        readonly path = 'write';
        readonly radio = 'ft3185';
        readonly openBaud = 9600;
        freed = 0;
        free(): void {
          this.freed += 1;
        }
      }
      return { ...real, Ft3185Read: FakeWrite };
    });
    const { createWebRadio } = await import('../../src/webRadio.ts');
    const { MockSerial } = await import('../support/mockSerial.ts');
    const port = new MockSerialPort({ usbVendorId: 0x26aa, usbProductId: 0x002d });
    const radio = createWebRadio(() => ({ navigator: { serial: new MockSerial([port]) } }));
    const chosen = (await radio.choosePort!())!;
    await expect(radio.read({ port: chosen.name, radio: 'ft3185' }, () => undefined)).rejects.toMatchObject({
      kind: 'refused',
      message: expect.stringContaining('read-path machines only'),
    });
    expect(port.opens).toEqual([]);
    expect(port.written).toEqual([]);
  });
});
