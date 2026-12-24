// Entry point of the quick ask box (quick.html); the box itself is js/quickask.js.

import './diag.js'; // first: listens for errors before any page code runs
import { followMainLook } from './look.js';
import { startAnnouncer } from './announce.js';
import { startQuickAsk } from './quickask.js';
import { $, setText } from './dom.js';

followMainLook();
startAnnouncer();
if (window.__TAURI__?.core) startQuickAsk(window.__TAURI__);
else setText($('#quick-keys'), 'Open this box from Observatory.');
