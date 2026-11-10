/// <reference types="vite/client" />
// The entry of the desktop application: the shared front end with the desktop Platform. Nothing here touches a radio:
// the ports are listed and the radio is read only when the user presses the buttons of the Radio tab.
import { mount } from '@jayt/ui';
import { createDesktopPlatform } from './desktopPlatform.ts';
import { tauriBridge } from './tauriBridge.ts';

const target = document.getElementById('app');
if (!target) throw new Error('the page has no #app element');
mount({ target, platform: createDesktopPlatform(tauriBridge) });
