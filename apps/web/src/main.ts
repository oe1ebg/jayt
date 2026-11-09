// The entry of the web tool: the shared front end with the plain-browser Platform (open by file picker or drop, save by
// download) and, read only, a radio over WebSerial. Nothing here touches `navigator.serial`: the radio panel asks the browser
// when the user clicks "Choose port" (SPEC R18).
import { createBrowserPlatform, mount } from '@jayt/ui';
import { createWebRadio } from './webRadio.ts';

const target = document.getElementById('app');
if (!target) throw new Error('the page has no #app element');
mount({ target, platform: { ...createBrowserPlatform(), radio: createWebRadio() } });
