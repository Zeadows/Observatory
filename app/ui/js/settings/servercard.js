// Stage 7: Settings › Model › Your own server, a connection to a server that speaks the OpenAI
// chat API (llama-server and others), and the workspace access rows that it shares with Ollama
// on another computer. The words are serverfmt.js. Built once; `sync` only rewrites what changed.

import { errorText } from '../chat/chatfmt.js';
import { el, setText, setHidden } from '../dom.js';
import { button, card, note, resetButton, row, showNote } from './ui.js';
import { resetLine } from './resetrow.js';
import { CONTEXT_DEFAULT, CONTEXT_MAX, CONTEXT_MIN, contextInput, serverStatus } from './serverfmt.js';

/**
 * What another computer's models may do in the workspace: read, change, run commands. Each has
 * its own Allow and Revoke. `change(capability, allow)` saves it.
 */
export function buildWorkspaceAccess(parent, change) {
  const box = el('div', 'remote-workspace');
  box.append(el('p', 'set-help', 'What this computer’s models may do in Coding chats. Each starts off and covers the Developer folders you have when you allow it. Here Bypass works like Manual, and Auto asks before project checks. After it changes files or runs a command, project trust and saved command approvals end for every project, in your workspace or not, so the next run here asks again.'));
  const rows = [
    ['read', 'Read workspace files'], ['write', 'Change workspace files'], ['execute', 'Run commands on this PC'],
  ].map(([cap, label]) => {
    const item = row(box, label);
    const status = el('span', 'set-help');
    const allow = button('Allow');
    const revoke = button('Revoke');
    allow.setAttribute('aria-label', `Allow ${label.toLowerCase()}`);
    revoke.setAttribute('aria-label', `Revoke permission to ${label.toLowerCase()}`);
    item.control.classList.add('set-buttons');
    item.control.append(status, allow, revoke);
    allow.addEventListener('click', () => change(cap, true));
    revoke.addEventListener('click', () => change(cap, false));
    return { cap, status, allow, revoke };
  });
  parent.append(box);
  return {
    sync(config, saving) {
      setHidden(box, !config?.approved || config.thisPc === true);
      for (const { cap, status, allow, revoke } of rows) {
        const { allowed = 0, total = 0, hasGrant = false } = config?.workspace?.[cap] ?? {};
        setText(status, total === 0 ? 'Add folders in Developer settings' : allowed === 0 ? 'Off' : `${allowed} of ${total} folders`);
        allow.hidden = total > 0 && allowed === total;
        allow.disabled = saving || total === 0;
        revoke.hidden = !hasGrant;
        revoke.disabled = saving;
      }
    },
  };
}

/** `catalog()` is the Settings page's last model list, for the line that says how it went. */
export function buildServerCard(parent, settings, { catalog }) {
  const api = settings.api;
  const box = card(parent, 'Your own server',
    'Use the models of a program that offers the OpenAI chat API, such as llama.cpp’s llama-server. Nothing is contacted until you add an address. A server on this PC works like this PC’s Ollama. A server on another computer receives your chats and attachments, and its workspace access starts off and needs separate approval. HTTP does not encrypt the connection.');
  const form = el('form', 'set-card-form remote-ollama-form');
  form.noValidate = true;
  box.append(form);

  const addressRow = row(form, 'Server address',
    'An address on this PC or your own network, with its port. Internet addresses and cloud services are refused, and servers that need an API key are not supported yet.');
  addressRow.row.classList.add('set-row-wide');
  const address = el('input', 'set-select');
  address.type = 'url';
  address.maxLength = 512;
  address.placeholder = 'http://127.0.0.1:8080';
  address.setAttribute('aria-label', 'Server address');
  address.autocomplete = 'off';
  address.spellcheck = false;
  addressRow.control.append(address);

  const contextRow = row(form, 'Context length',
    'How many tokens the server’s models can see at once. Only used when the server doesn’t report it (llama-server does). Until you set it, it is only assumed, so Observatory summarises older messages later.');
  const context = el('input', 'set-number num');
  context.type = 'number';
  context.min = String(CONTEXT_MIN);
  context.max = String(CONTEXT_MAX);
  context.step = '1';
  context.setAttribute('aria-label', 'Context length');
  const contextReset = resetButton('Reset', () => {
    context.value = String(defaultContext());
    sync();
    context.focus();
  });
  contextRow.control.append(contextReset.el, context);

  const bar = el('div', 'set-bar');
  const save = button('Save server', 'btn btn-primary');
  save.type = 'submit';
  const reset = resetLine('Your own server', 'Off', () => update(null));
  bar.append(reset.el, save);
  form.append(bar);

  const status = note(box);
  status.setAttribute('role', 'status');
  const access = buildWorkspaceAccess(box, (workspaceCapability, allow) => update({ address: saved.address, workspaceCapability, allow }));
  const result = note(box);
  box.append(el('p', 'set-help', 'Observatory uses the server as it is. It can’t download, load, unload, delete or test its models, and Game mode can’t free its memory. Coding search and Knowledge indexing don’t use it either: they need an embedding model in this PC’s Ollama, and search by keywords without one. Some servers can pass requests on to an online service. Observatory can’t see that, so check how yours is set up.'));

  let saving = false;
  let saved = { address: '', context: '' };
  /** The model list from before the last save: it says nothing about the server saved since. */
  let outdated = null;
  const config = () => settings.current?.compatibleServer ?? null;
  const defaultContext = () => config()?.defaultContextLength ?? CONTEXT_DEFAULT;

  function fill() {
    address.value = saved.address;
    context.value = saved.context;
  }

  function sync() {
    const now = config();
    const next = { address: now?.address ?? '', context: String(now?.contextLength ?? defaultContext()) };
    if (next.address !== saved.address || next.context !== saved.context) {
      saved = next;
      fill();
    }
    const ready = Boolean(settings.current) && !saving;
    const typed = contextInput(context.value, defaultContext());
    const changed = address.value.trim() !== saved.address
      || (typed.value ?? defaultContext()) !== Number(saved.context);
    reset.sync(!now);
    address.disabled = context.disabled = !ready;
    contextReset.show(ready && Number(context.value) !== defaultContext(), `Back to ${defaultContext()}`);
    save.disabled = !ready || !address.value.trim() || Boolean(typed.problem) || (!changed && now?.approved !== false);
    setText(save, saving ? 'Saving…' : now?.approved === false ? 'Confirm server' : 'Save server');
    context.setAttribute('aria-invalid', String(Boolean(typed.problem)));
    const line = typed.problem ? { text: typed.problem, level: 'error' } : serverStatus(now, catalog() === outdated ? null : catalog());
    showNote(status, line?.text ?? null, line?.level ?? 'info');
    access.sync(now, saving);
  }

  async function update(value) {
    if (saving) return;
    saving = true;
    showNote(result, null);
    sync();
    try {
      const stored = await api.saveCompatibleServer(value);
      if (!value?.workspaceCapability) outdated = catalog();
      settings.adopt(stored);
      fill(); // the address as it was saved (without a trailing /v1, for example)
      if (value?.workspaceCapability) {
        showNote(result, value.allow ? 'Workspace access updated.' : 'Workspace access revoked.');
      } else {
        showNote(result, value ? 'Saved. Choose one of its models here or in Chat to use it.'
          : 'Server removed. Its address and workspace approvals are cleared.');
        window.dispatchEvent(new Event('observatory:models-changed'));
      }
    } catch (err) {
      showNote(result, errorText(err), 'error');
    } finally {
      saving = false;
      sync();
    }
  }

  address.addEventListener('input', sync);
  context.addEventListener('input', sync);
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    if (save.disabled) return;
    const typed = contextInput(context.value, defaultContext());
    update({ address: address.value.trim(), contextLength: typed.value });
  });
  context.value = String(defaultContext());
  saved.context = context.value;

  return {
    sync,
    /** "Increase context" in a chat with one of its models. */
    focusContext() {
      contextRow.row.scrollIntoView({ block: 'center' });
      context.focus();
    },
  };
}
