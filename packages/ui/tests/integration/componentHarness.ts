// Helpers of the component flows of the integration tier: mount the App over a Platform and a session, nothing else. The hosts
// are the fakes of tests/support; no radio, no port.
import { render } from '@testing-library/svelte';
import { classifyPorts } from 'jayt';
import type { PortDescription } from 'jayt';
import App from '../../src/App.svelte';
import type { Platform } from '../../src/platform.js';
import { createSession } from '../../src/session.js';
import type { Session } from '../../src/session.js';

/** Mount the whole App on a platform and a session (a fresh session unless one is given); the session is returned. */
export function mountApp(platform: Platform, session: Session = createSession()): Session {
  render(App, { props: { platform, session } });
  return session;
}

/** Two made-up serial ports, the samples of the binding contract (spec/dictionary/binding_api.json): one a candidate, one not. */
export const PORTS: PortDescription[] = [
  { name: '/dev/cu.example', kind: 'usb', vid: 4292, pid: 60016, interface: 0 },
  { name: '/dev/cu.other', kind: 'unknown' },
];

/** The ports the Radio tab offers for `PORTS`, as jayt classifies them. */
export function offeredPorts(): string[] {
  return classifyPorts(PORTS)
    .filter((p) => p.offered)
    .map((p) => p.name);
}

/** The text of an element with its white space collapsed (what a reader sees). */
export function textOf(el: Element): string {
  return (el.textContent ?? '').replace(/\s+/g, ' ').trim();
}
