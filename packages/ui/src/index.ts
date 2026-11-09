// `@jayt/ui`: the shared front end. `mount` starts the application in an element with the Platform the host provides.
import { mount as svelteMount } from 'svelte';
import App from './App.svelte';
import { createSession } from './session.js';
import type { Session } from './session.js';
import type { Platform } from './platform.js';

export * from './logic.js';
export type * from './platform.js';
export { createBrowserPlatform } from './browserPlatform.js';

export interface MountOptions {
  target: HTMLElement;
  platform: Platform;
  /** A session to use (tests, or a host that opens a file before the UI starts); a new one by default. */
  session?: Session;
}

export function mount(options: MountOptions): Session {
  const session = options.session ?? createSession();
  svelteMount(App, { target: options.target, props: { platform: options.platform, session } });
  return session;
}
