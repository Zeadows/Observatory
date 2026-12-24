// What a box's settings can be chosen from: the models, knowledge collections and chats of the
// app, and the files and folders I picked. Also the words a setting is shown with, in a box and
// in the side panel. Models use the same list, order and names as the chat's picker.

import { el } from '../dom.js';
import { openPopover } from '../popover.js';
import { embeddingOnly, groupModels, isPinned, machineName, shortName } from '../chat/modelpick.js';
import { errorText, modelDisplayName, sizeLabel } from '../chat/chatfmt.js';
import { numberText } from './wffield.js';

const PICKED = new Set(['file', 'folder', 'save']);
const LISTED = new Set(['choice', 'model', 'collections', 'chat']);

export const isListed = (setting) => LISTED.has(setting.field);
export const isPicked = (setting) => PICKED.has(setting.field);

/** How a setting's value reads: { text, quiet?, missing? }. `known` is what has been loaded. */
export function describeSetting(setting, value, known) {
  switch (setting.field) {
    case 'number': case 'slider': return { text: numberText(setting, value) };
    case 'optional': return value === null ? { text: 'Not set', quiet: true } : { text: numberText(setting, value) };
    case 'choice': return { text: setting.options.find(([id]) => id === value)?.[1] ?? value };
    case 'toggle': return { text: value ? 'On' : 'Off' };
    case 'file': case 'folder': case 'save': {
      if (!value) return { text: 'Choose…', missing: true };
      const pick = known.picks[value.pick];
      return pick ? { text: pick.name, title: pick.path } : { text: 'Choose again…', missing: true };
    }
    case 'model': {
      if (!value) {
        const name = known.defaultModel;
        return { text: name ? `Default (${shortName(name).name})` : 'Default model', quiet: true };
      }
      const { name, tag } = shortName(value);
      const gone = known.models && !known.models.some((m) => m.name === value);
      return { text: tag && tag !== 'latest' ? `${name}:${tag}` : name, missing: Boolean(gone), title: gone ? 'This model is not installed.' : modelDisplayName(value) };
    }
    case 'collections': {
      if (!value.length) return { text: 'Choose…', missing: true };
      const names = value.map((id) => known.collections?.find((c) => c.id === id)?.name).filter(Boolean);
      if (known.collections && names.length < value.length) return { text: names.length ? `${names.join(', ')}, and one that is gone` : 'Choose again…', missing: true };
      return { text: names.join(', ') || `${value.length} chosen` };
    }
    case 'chat': {
      if (!value) return { text: 'A new chat', quiet: true };
      const chat = known.chats?.find((c) => c.id === value);
      return chat ? { text: chat.title || 'New chat' } : { text: known.chats ? 'Choose again…' : 'A chat', missing: Boolean(known.chats) };
    }
    default: return value ? { text: value.replace(/\s*\n\s*/g, ' ⏎ ') } : { text: setting.hint || 'Empty', quiet: true };
  }
}

/** `invoke` calls the core, `settings` are the app's settings. */
export function createSources({ invoke, settings, onChange }) {
  const known = { models: null, reachable: null, collections: null, chats: null, picks: {}, defaultModel: settings.current?.model ?? '' };
  const details = new Map();
  settings.onChange((s) => {
    known.defaultModel = s?.model ?? '';
    onChange();
  });

  async function load(key, command, args, take) {
    try {
      known[key] = take(await invoke(command, args));
    } catch {
      known[key] ??= null; // shown as not known; the run itself says what is wrong
    }
  }

  async function refresh() {
    await Promise.all([
      load('models', 'chat_models', {}, (r) => {
        known.reachable = r.reachable === true;
        return r.reachable ? r.models : known.models;
      }),
      load('collections', 'knowledge_list', {}, (r) => r.collections.filter((c) => c.state === 'ok')),
      load('chats', 'chats_list', {}, (r) => r),
    ]);
    onChange();
  }

  // As in the chat: a model that only makes embeddings can't answer, so it is not offered. What a
  // model can do is asked once each, when the list is first opened.
  const chatModels = () => (known.models ?? []).filter((m) => !embeddingOnly(details.get(m.name)));

  async function loadDetails() {
    const missing = (known.models ?? []).filter((m) => !details.has(m.name));
    for (const m of missing) {
      details.set(m.name, null);
      try { details.set(m.name, await invoke('models_details', { name: m.name })); } catch { /* not known: offered */ }
    }
    return missing.length > 0;
  }

  function groupsFor(setting, value) {
    if (setting.field === 'choice') {
      return [{ options: setting.options.map(([id, main], i) => ({ id, main, key: i < 9 ? i + 1 : undefined, selected: id === value })) }];
    }
    if (setting.field === 'model') {
      const all = groupModels(chatModels(), { pinned: (name) => isPinned(settings.current, name) });
      return [
        { options: [{ id: '', main: 'Default model', sub: known.defaultModel ? `Now ${modelDisplayName(known.defaultModel)}. Follows Settings.` : 'Follows Settings', selected: !value, search: 'default model settings' }] },
        ...all.map((g) => ({
          label: g.label,
          options: g.entries.map(({ model }) => {
            const { name, prefix, tag } = shortName(model.name);
            return {
              id: model.name,
              main: tag && tag !== 'latest' ? `${name}:${tag}` : name,
              sub: [prefix, g.label === 'Pinned' && model.machine ? machineName(model.machine) : ''].filter(Boolean).join(' · ') || undefined,
              tail: model.size ? sizeLabel(model.size) : undefined,
              title: modelDisplayName(model.name),
              search: `${modelDisplayName(model.name)} ${g.label}`,
              selected: model.name === value,
            };
          }),
        })),
      ];
    }
    if (setting.field === 'collections') {
      return [{
        options: (known.collections ?? []).map((c) => ({
          id: c.id, main: c.name, sub: c.files === undefined ? undefined : `${c.files} file${c.files === 1 ? '' : 's'}`, search: c.name, selected: value.includes(c.id),
        })),
      }];
    }
    return [
      { options: [{ id: '', main: 'A new chat', sub: 'Made each run', selected: !value, search: 'new chat' }] },
      { label: 'Chats', options: (known.chats ?? []).slice(0, 200).map((c) => ({ id: c.id, main: c.title || 'New chat', search: c.title || 'New chat', selected: c.id === value })) },
    ];
  }

  /**
   * Opens the list for a setting beside `anchor`. `onPick(value)` gets each choice; collections
   * stay open to choose several.
   */
  function openList(setting, value, anchor, onPick, onClose) {
    let now = value;
    const names = { model: ['Model', 'Search models', 'No model matches.'], collections: ['Collections', 'Search collections', 'No collection. Make one in Library › Knowledge.'], chat: ['Chat', 'Search chats', 'No chat matches.'] }[setting.field];
    const picker = openPopover({
      anchor,
      label: setting.label,
      heading: names?.[0] ?? null,
      note: setting.field === 'model' && known.reachable === false ? 'Local AI is off, so this is the list from before. The status chip turns it on.' : setting.help || null,
      className: setting.field === 'model' ? 'model-popover' : '',
      search: names ? { label: names[1], placeholder: names[1], empty: names[2] } : null,
      groups: groupsFor(setting, now),
      footer: setting.field === 'collections' ? () => {
        const done = el('button', 'btn btn-small', 'Done');
        done.type = 'button';
        done.addEventListener('click', () => picker.close());
        return [done];
      } : null,
      onPick: (id, list) => {
        if (setting.field === 'collections') {
          now = now.includes(id) ? now.filter((x) => x !== id) : [...now, id];
          onPick(now);
          list.update(groupsFor(setting, now));
          return;
        }
        list.close();
        onPick(id);
      },
      onClose,
    });
    if (setting.field === 'model') {
      loadDetails().then((news) => { if (news && picker.isOpen()) picker.update(groupsFor(setting, now)); });
    }
    return picker;
  }

  /** The system's file or folder dialog. Resolves { pick } or null; the path stays in the core. */
  async function pickPath(setting, suggest = '') {
    const pick = await invoke('workflow_pick', { kind: setting.field, suggest });
    if (!pick) return null;
    known.picks[pick.id] = pick;
    onChange();
    return { pick: pick.id };
  }

  return {
    known,
    refresh,
    openList,
    pickPath,
    describe: (setting, value) => describeSetting(setting, value, known),
    setPicks(picks) {
      known.picks = { ...picks };
      onChange();
    },
    errorText,
  };
}
