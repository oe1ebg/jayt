// E2E-5: the main flow for one FTX-1 and one FT-3185 fixture of conformance/files. Both have a channel list with a named first
// entry and enum settings (the FTX-1 image fixtures carry no settings, so an RT Systems file is used; neither fixture needs a
// country: exportCountry() is undefined for both, and the page opens files without one).
import { runMainFlow } from './support/flow.js';
import { test } from './support/test.js';

test('FTX-1: load, edit a channel name and a setting, export JSON, equal the core document', async ({ page }) => {
  await runMainFlow(page, 'synthetic_ftx1_rt_settings.FTX1');
});

test('FT-3185: load, edit a channel name and a setting, export JSON, equal the core document', async ({ page }) => {
  await runMainFlow(page, 'synthetic_ft3185_image_settings.bin');
});
