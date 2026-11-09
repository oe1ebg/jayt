// Synthetic inputs of the unit tier: nothing from conformance/, nothing from a real radio. The samples are those of the
// binding contract (spec/dictionary/binding_api.json "samples"): an all-zero FTX-1 image and an FT-3185 image built from
// the minimal document.
import { build } from 'jayt';
import type { Platform } from '../../src/platform.js';

/** The smallest FTX-1 file that detects and parses: an all-zero memory-channel image. */
export function ftx1Image(): Uint8Array {
  return new Uint8Array(129011);
}

/** A small FT-3185 memory image (USA factory defaults), which has settings. */
export function ft3185Image(): Uint8Array {
  return build({ radio: 'FT-3185', source: { format: 'ft3185_image' } } as never, { region: 'USA' }).data;
}

export interface FakePlatform extends Platform {
  saved: Array<{ name: string; data: Uint8Array | string; mime: string | undefined }>;
  /** What the next openFile answers. */
  next: Array<{ name: string; bytes: Uint8Array } | null>;
}

export function fakePlatform(): FakePlatform {
  const p: FakePlatform = {
    name: 'test',
    saved: [],
    next: [],
    async openFile() {
      return p.next.shift() ?? null;
    },
    async saveBytes(name, bytes, mime) {
      p.saved.push({ name, data: bytes, mime });
      return true;
    },
    async saveText(name, text, mime) {
      p.saved.push({ name, data: text, mime });
      return true;
    },
  };
  return p;
}
