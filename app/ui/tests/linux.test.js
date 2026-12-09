// S9: the page's Linux wording and what it hides there. The core tells the page its system
// (`startup_status.platform`); everything here is pure, so it runs under `node --test`.

import { test, afterEach } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { setPlatform, platform, isLinux } from '../js/platform.js';
import { localAiView, systemRows } from '../js/setup/setupfmt.js';
import { LINKS, OLLAMA_LINUX_INSTALL_COMMAND } from '../js/setup/links.js';
import { localImportShown } from '../js/settings/datafmt.js';
import {
  notifyOnly, updateActions, statusLine, noticeFor, disclosureText, LINUX_MODE_NOTE,
} from '../js/updatesfmt.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (p) => readFileSync(join(ui, p), 'utf8');

afterEach(() => setPlatform('windows'));

test('the platform comes from the core, Windows until it says otherwise', () => {
  assert.equal(platform(), 'windows');
  assert.equal(isLinux(), false);
  setPlatform('linux');
  assert.equal(isLinux(), true);
  for (const junk of [undefined, null, '', 'Linux', 'freebsd', 42]) {
    setPlatform(junk);
    assert.equal(platform(), 'linux', String(junk));
  }
  setPlatform('windows');
  assert.equal(isLinux(), false);
  // main.js sets it from the core's first answer, before any page starts.
  const main = read('js/main.js');
  assert.match(main, /setPlatform\(status\?\.platform\)/);
  assert.ok(main.indexOf('setPlatform(status?.platform)') < main.indexOf('startShell()'));
  // The preview bundles it before anything that uses it.
  const bundle = read('../preview/bundle.py');
  assert.ok(bundle.indexOf("'js/platform.js'") < bundle.indexOf("'js/setup/setupfmt.js'"));
});

test('an Ollama started outside: the tray icon on Windows, systemctl on Linux (never run)', () => {
  const on = { state: 'on', owner: 'outside' };
  assert.match(localAiView(on).title, /tray icon/);
  setPlatform('linux');
  const t = localAiView(on).title;
  assert.match(t, /system service/);
  assert.match(t, /systemctl stop ollama/);
  assert.doesNotMatch(t, /tray/);
});

test('the models folder row names the Linux service and is honest when it can’t tell', () => {
  const row = (models) => systemRows(null, { models }).find((r) => r.id === 'disk');
  setPlatform('linux');
  const service = row({ folder: '/usr/share/ollama/.ollama/models', source: 'service', freeBytes: 50e9, drive: null });
  assert.match(service.value, /free on the drive \(the Ollama service’s models folder: \/usr\/share\/ollama\/\.ollama\/models\)/);
  assert.match(row({ folder: '/data/m', source: 'service-ollama-models', freeBytes: 50e9 }).value, /set by OLLAMA_MODELS in its settings/);
  const unknown = row({ folder: null, source: null, freeBytes: null });
  assert.equal(unknown.state, 'unknown');
  assert.match(unknown.value, /service’s settings don’t say/);
  setPlatform('windows');
  assert.equal(row({}).value, 'Can’t tell where Ollama keeps its models');
});

test('Linux gets Ollama’s install command to copy, never run, and its own download page', () => {
  assert.equal(OLLAMA_LINUX_INSTALL_COMMAND, 'curl -fsSL https://ollama.com/install.sh | sh');
  assert.equal(LINKS.ollamaDownloadLinux, 'https://ollama.com/download/linux');
  const wizard = read('js/setup/wizard.js');
  const linux = wizard.slice(wizard.indexOf('function linuxInstall'), wizard.indexOf('function ollama()'));
  assert.match(linux, /navigator\.clipboard\.writeText\(OLLAMA_LINUX_INSTALL_COMMAND\)/);
  assert.match(linux, /api\.openExternal\(LINKS\.ollamaDownloadLinux\)/);
  assert.match(linux, /asks for your password/);
  assert.match(linux, /never runs it/);
  // Shown as text only; nothing on the page can run a command.
  assert.match(linux, /el\('code', 'set-path', OLLAMA_LINUX_INSTALL_COMMAND\)/);
  assert.doesNotMatch(wizard, /invoke\(|shell|spawn/i);
  // On Linux the step never says Start menu, and the preferences don't offer "Stop on close".
  assert.match(wizard, /isLinux\(\) \? 'Ollama is installed but not running\. Turn it on here, or start its service in a terminal: sudo systemctl start ollama'/);
  assert.match(wizard, /if \(!isLinux\(\)\) \{\s*form\.append\(checkRow\('Stop local AI when Observatory closes'/);
});

test('Settings on Linux: the ownership check is explained; no unsigned or stop-on-close switch', () => {
  const card = read('js/settings/localaicard.js');
  const linux = card.slice(card.indexOf('if (isLinux())'), card.indexOf('} else rows.push('));
  assert.match(linux, /LINUX_OWNERSHIP_NOTE/);
  assert.doesNotMatch(linux, /switchRow/);
  // "Stop on close" is shown as fixed, with the reason the core sends.
  assert.match(linux, /s\?\.localAi\?\.fixed\?\.stopOnClose/);
  assert.match(linux, /'Always on'/);
  const rest = card.slice(card.indexOf('} else rows.push('));
  assert.match(rest, /switchRow\('stopOnClose'/);
  assert.match(rest, /switchRow\('allowUnsigned'/);
  assert.match(card, /belong to you or to the system \(root\)/);
});

test('LOCAL import shows on Linux only when a LOCAL folder is set', () => {
  assert.equal(localImportShown(false, {}), true);
  assert.equal(localImportShown(false, null), true);
  assert.equal(localImportShown(true, {}), false);
  assert.equal(localImportShown(true, null), false);
  assert.equal(localImportShown(true, { localDataFolder: '  ' }), false);
  assert.equal(localImportShown(true, { localDataFolder: '/home/me/LOCAL/app/data' }), true);
  assert.match(read('js/settings/data.js'), /setHidden\(c, !localImportShown\(isLinux\(\), settings\?\.current\)\)/);
});

test('updates on Linux: told a version exists, the releases page opens, nothing downloads', () => {
  const linux = { canInstall: false, releasesPage: 'https://github.com/Zeadows/Observatory-releases/releases/latest', current: '0.1.0' };
  const win = { canInstall: true, current: '0.1.0' };
  const available = { state: 'available', release: { version: '0.2.0' } };
  assert.equal(notifyOnly({ ...linux }), true);
  assert.equal(notifyOnly(win), false);
  assert.equal(notifyOnly({}), false, 'an older core: as before');
  assert.deepEqual(updateActions({ ...linux, ...available }), ['notes', 'releases']);
  assert.deepEqual(updateActions({ ...win, ...available }), ['notes', 'download']);
  for (const state of ['none', 'failed', 'idle']) {
    const acts = updateActions({ ...linux, state });
    assert.deepEqual(acts, ['check', 'releases'], state);
  }
  assert.deepEqual(updateActions({ ...linux, state: 'checking' }), []);
  assert.match(statusLine({ ...linux, ...available }), /Download it from the releases page/);
  assert.match(statusLine({ ...linux, state: 'none' }), /No newer version for Linux was found \(you have 0\.1\.0\)/);
  assert.match(statusLine({ ...win, state: 'none' }), /You have the newest version/);
  assert.match(noticeFor({ ...linux, ...available }).text, /releases page/);
  assert.match(disclosureText('github.com', { notify: true })[2], /nothing is downloaded or installed/);
  assert.match(disclosureText('github.com')[2], /checks its signature/);
  assert.match(LINUX_MODE_NOTE, /only tells you a new version exists/);
  // The page opens the core's address through the checked open_external; no address here.
  const updates = read('js/updates.js');
  assert.match(updates, /api\.openExternal\(url\)/);
  assert.match(updates, /const url = status\?\.releasesPage;/);
});
