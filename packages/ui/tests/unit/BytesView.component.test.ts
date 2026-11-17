// @vitest-environment jsdom
// Unit tier: the byte map of an opened file (coverage, regions, hex dump) on a made-up image.
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import BytesView from '../../src/components/BytesView.svelte';
import { createSession } from '../../src/session.js';
import { documentSession, ft3185Session, ftx1Session } from './component-support.js';

afterEach(cleanup);

describe('BytesView', () => {
  it('says a radio document has no bytes, and so does an empty session', () => {
    const doc = documentSession();
    render(BytesView, { props: { st: doc.state, session: doc } });
    expect(screen.getByText(/A radio document has no bytes/)).toBeTruthy();
    cleanup();
    const empty = createSession();
    render(BytesView, { props: { st: empty.state, session: empty } });
    expect(screen.getByText(/A radio document has no bytes/)).toBeTruthy();
  });

  it('shows the coverage, the strip, the regions and a hex dump of the first region', () => {
    const session = ftx1Session();
    render(BytesView, { props: { st: session.state, session } });
    expect(screen.getByRole('heading', { name: 'Bytes' })).toBeTruthy();
    expect(screen.getByText(/of the bytes are understood/)).toBeTruthy();
    expect(screen.getByRole('img', { name: 'Byte map of the file, to scale' })).toBeTruthy();
    expect(screen.getByRole('table', { name: 'Coverage' })).toBeTruthy();
    expect(screen.getByRole('heading', { level: 3 })).toBeTruthy();
    expect(screen.getByLabelText('Hex dump of the region')).toBeTruthy();
  });

  it('shows the hex dump of another region when its row is clicked', async () => {
    const session = ft3185Session();
    render(BytesView, { props: { st: session.state, session } });
    const regions = screen.getAllByRole('table').find((t) => within(t).queryByRole('columnheader', { name: 'Region' }));
    expect(regions).toBeDefined();
    const rows = within(regions!).getAllByRole('row').slice(1);
    const last = rows[rows.length - 1]!;
    await fireEvent.click(last);
    const first = within(last).getAllByRole('cell')[0]!;
    expect(screen.getByRole('heading', { level: 3 }).textContent?.trim()).toBe(first.textContent?.trim());
  });
});
