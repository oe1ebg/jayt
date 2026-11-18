// E2E: the read plan and the EX key picker of the FTX-1 Radio panel, with the no-port serial mock (it offers no port). Both
// render and stay disabled until there is a port to read from; nothing is sent.
import { expect, test } from './support/test.js';
import { pageUrl } from './support/page.js';

test('the FTX-1 panel shows the read plan and the EX key picker, disabled without a port', async ({ page }) => {
  await page.goto(pageUrl);
  await page.getByRole('button', { name: 'Read from a radio…' }).click();
  await expect(page.getByRole('heading', { name: 'Read from a radio' })).toBeVisible();
  await page.getByRole('button', { name: 'Choose port…' }).click();
  await expect(page.getByLabel('Port', { exact: true }).locator('option')).toHaveCount(0);

  // the radio is the FTX-1 (no port to detect another one from)
  // (the select sits in a label, so its accessible name carries the option texts too: match the start)
  await expect(page.getByRole('combobox', { name: /^Radio\b/ })).toHaveValue('ftx1');

  // the read plan: one radio group, three options, none usable without a port
  const plan = page.getByRole('radiogroup', { name: 'Read plan' }).or(page.getByRole('group', { name: 'Read plan' }));
  await expect(plan).toBeVisible();
  for (const name of ['Whole image (RT)', 'ADMS channels', 'No image']) {
    await expect(plan.getByRole('radio', { name })).toBeVisible();
    await expect(plan.getByRole('radio', { name })).toBeDisabled();
  }

  // the EX key picker: a labelled filter and a group of checkboxes, disabled as well
  await expect(page.getByRole('textbox', { name: /EX key/i })).toBeVisible();
  await expect(page.getByRole('textbox', { name: /EX key/i })).toBeDisabled();
  const keys = page.getByRole('group', { name: /EX keys?/i });
  await expect(keys).toBeVisible();
  const boxes = keys.getByRole('checkbox');
  expect(await boxes.count()).toBeGreaterThan(0);
  for (const box of await boxes.all()) await expect(box).toBeDisabled();

  // reading stays impossible
  await expect(page.getByRole('button', { name: 'Read', exact: true })).toBeDisabled();
});
