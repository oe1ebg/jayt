// The entry of the web viewer: the shared front end with the plain-browser Platform (open by file picker or drop, save by
// download, no radio).
import { createBrowserPlatform, mount } from '@jayt/ui';

const target = document.getElementById('app');
if (!target) throw new Error('the page has no #app element');
mount({ target, platform: createBrowserPlatform() });
