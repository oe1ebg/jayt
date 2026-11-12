// Integration tier: the Radio tab's read over the conformance images. A fake radio hands out the image of a fixture; the read
// opens it in the session by content, and the result stays in `session.lastRead` after the tab switch, so "Save image" offers
// exactly the bytes that were read. No DOM, no radio.
import { describe, expect, it } from 'vitest';
import type { Platform } from '../../src/platform.js';
import { readIntoSession, saveLastImage } from '../../src/radio.js';
import { createSession } from '../../src/session.js';
import { readBytes } from '../support/conformance.js';
import { fakePlatform } from '../support/samples.js';

const cases = [
  { name: 'synthetic_ft3185_image_basic.bin', radio: 'ft3185' as const, format: 'ft3185_image' },
];

describe('a read of a conformance image', () => {
  it.each(cases)('is opened, kept past the tab switch and saved byte for byte: $name', async ({ name, radio, format }) => {
    const bytes = readBytes('files', name);
    const fake = fakePlatform();
    const platform: Platform = {
      ...fake,
      radio: {
        async listPorts() {
          return [];
        },
        async identify() {
          return {};
        },
        async read(_request, onProgress) {
          onProgress({ type: 'progress', phase: 'clone', done: 1, total: 4, unit: 'frames' } as never);
          return { image: bytes, details: {} };
        },
      },
    };
    const session = createSession();
    const percents: (number | null)[] = [];
    const r = await readIntoSession(platform, session, 'P', radio, (_t, a) => percents.push(a.total > 0 ? (100 * a.done) / a.total : null));
    expect(r.ok && r.value.opened).toBe(true);
    expect(percents).toEqual([25]);
    expect(session.state.source?.detected?.format).toBe(format);
    // another tab, then back: the image is still there
    expect(session.lastRead.get()?.image?.bytes).toEqual(bytes);
    expect(await saveLastImage(platform, session)).toBe(true);
    expect(fake.saved).toHaveLength(1);
    expect(fake.saved[0]!.data).toEqual(bytes);
  });
});
