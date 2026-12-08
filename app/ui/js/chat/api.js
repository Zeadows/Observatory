// The Chat page's door to the Rust core for chats (settings go through settings/store.js).
// Command names, argument names and shapes are those of
// docs/architecture/2026-12-09-phase2c-chat-contract.md; change that file first.
// Rejections are plain-English strings from Rust (see chatfmt.errorText).

/** Wraps `tauri.core.invoke` and `tauri.core.Channel` for the chat commands. */
export function chatApi(tauri) {
  const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
  /** A Channel whose messages (one JSON object each) go to `onEvent`. */
  const channel = (onEvent) => {
    const ch = new tauri.core.Channel();
    ch.onmessage = onEvent;
    return ch;
  };
  return {
    /** { reachable, version, models: ModelInfo[], error }; never rejects for "Ollama is off". */
    models: () => invoke('chat_models'),
    /** ChatSummary[] newest first; with a query, search results with snippets. */
    list: (query) => invoke('chats_list', query ? { query } : {}),
    /** { chat: Chat (LOCAL v1 format) | null, busy: bool } — busy while a reply is written. */
    get: (id) => invoke('chat_get', { id }),
    rename: (id, title) => invoke('chat_rename', { id, title }),
    remove: (id) => invoke('chat_delete', { id }),
    /** Resolves when the turn has started; the reply arrives on `onEvent`. chatId null = new chat. */
    send: ({ chatId, content, model }, onEvent) =>
      invoke('chat_send', { chatId, content, model, onEvent: channel(onEvent) }),
    edit: ({ chatId, messageId, content, model }, onEvent) =>
      invoke('chat_edit', { chatId, messageId, content, model, onEvent: channel(onEvent) }),
    regenerate: ({ chatId, model }, onEvent) =>
      invoke('chat_regenerate', { chatId, model, onEvent: channel(onEvent) }),
    /** bool: whether a reply was running. */
    stop: (chatId) => invoke('chat_stop', { chatId }),
    /** Opens an http(s) link in the default browser; the core checks it strictly first. */
    openExternal: (url) => invoke('open_external', { url }),
  };
}
