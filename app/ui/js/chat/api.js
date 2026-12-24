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
    /**
     * { chat: Chat (LOCAL v1 format) | null, busy: bool, asking, versions, readOnly? } — busy while
     * a reply is written; `versions` (S6a): the messages that have other versions.
     */
    get: (id) => invoke('chat_get', { id }),
    /** S6a: shows another version of a message; answers what `get` answers. */
    switchVersion: (chatId, messageId) => invoke('chat_version_switch', { chatId, messageId }),
    /** S15: the branch tree, { rows }; with `full` each row has its messages (the export). */
    branches: (chatId, full = false) => invoke('chat_branches', { chatId, full }),
    /** S15: shows the branch a message is in, however far away; answers what `get` answers. */
    showBranch: (chatId, messageId) => invoke('chat_branch_show', { chatId, messageId }),
    /** S15: files on disk that a branch not shown changed. Changes nothing. */
    branchFiles: (chatId) => invoke('chat_branch_files', { chatId }),
    /** S15: { message, undo } of one saved reply, for replay. Changes nothing. */
    replay: (chatId, messageId) => invoke('chat_replay', { chatId, messageId }),
    rename: (id, title) => invoke('chat_rename', { id, title }),
    remove: (id) => invoke('chat_delete', { id }),
    /**
     * Resolves when the turn has started; the reply arrives on `onEvent`. chatId null = new chat.
     * `attachments`: upload ids (2d-2); the message may then be empty.
     * `continuedFrom`: for a new chat started from a summary, the chat it continues.
     * `knowledge` (S16): for a new chat, the collections it may search (null: none).
     */
    send: ({ chatId, content, model, attachments = [], continuedFrom = null, approvesPlan = null, checkOnly = false, knowledge = null }, onEvent) =>
      invoke('chat_send', { chatId, content, model, attachments, continuedFrom, approvesPlan, checkOnly, knowledge, onEvent: channel(onEvent) }),
    /**
     * `resendFiles` + `keepFiles`: your answer for that message's files (H6), else omit.
     * `resendAddress`: the connection the question was about (from its mark).
     * `resendNames`: the file names the question listed; Rust accepts the answer only for those.
     */
    edit: ({ chatId, messageId, content, model, resendFiles = null, keepFiles = null, resendAddress = null, resendNames = null }, onEvent) =>
      invoke('chat_edit', { chatId, messageId, content, model, resendFiles, keepFiles, resendAddress, resendNames, onEvent: channel(onEvent) }),
    /** `messageId` (S15): the reply to answer again; omit it for the last one. */
    regenerate: ({ chatId, model, messageId = null, resendFiles = null, keepFiles = null, resendAddress = null, resendNames = null }, onEvent) =>
      invoke('chat_regenerate', { chatId, model, messageId, resendFiles, keepFiles, resendAddress, resendNames, onEvent: channel(onEvent) }),
    /**
     * Review step 1: what this chat sends to the computer behind `model` ('include' its
     * earlier messages, or 'fresh': only new ones). `through` and `address` (the connection)
     * come from the refusal; if the connection changed since, nothing is saved. 'undo' puts
     * back the choice the last one replaced. 'saved' → { saved: null | { choice, through,
     * throughAt, at, origin, address } } for the connection in use now; 'forget' (with that
     * `address`) deletes it → { forgotten }. Those two take no `through` (pass null).
     */
    historyChoice: (chatId, model, choice, through, address = null) =>
      invoke('chat_history_choice', { chatId, model, choice, through, address }),
    /** bool: whether a reply was running. */
    stop: (chatId) => invoke('chat_stop', { chatId }),
    /** Opens an http(s) link in the default browser; the core checks it strictly first. */
    openExternal: (url) => invoke('open_external', { url }),
    // ---- attachments (2d-2) ----
    /** { attachment } for a file (base64 `data`); `pdf`: { text, pages, truncated } read here. */
    uploadAdd: (name, data, pdf) => invoke('upload_add', pdf ? { name, data, pdf } : { name, data }),
    /** { attachment, text }: exactly the text the model is given. */
    uploadText: (id) => invoke('upload_text', { id }),
    /** An attached image's bytes (ArrayBuffer), for thumbnails drawn on a canvas. */
    uploadImage: (id) => invoke('upload_image', { id }),
    /** Removes an attachment that has not been sent. */
    uploadDelete: (id) => invoke('upload_delete', { id }),
    // ---- side chat and HTML preview (2d-5) ----
    /** The default model and machine shown in the Side Chat composer. */
    sideDestination: () => invoke('side_chat_destination'),
    /**
     * A side question: `messages` is the whole side conversation [{ role, content }];
     * `mainChatId` (or null) lets the core add a read-only copy of that chat. Resolves the
     * `start` event; the reply arrives on `onEvent` and always ends with `done`. Never saved.
     */
    sideSend: (messages, mainChatId, destination, onEvent) =>
      invoke('side_chat_send', { messages, mainChatId, destination, onEvent: channel(onEvent) }),
    /** bool: whether a side reply was running. */
    sideStop: () => invoke('side_chat_stop'),
    /** { id, url } for a sanitised page (preview-sanitize.js); the core checks it again. */
    previewCreate: (html) => invoke('preview_create', { html }),
    // ---- pin, export, request bodies, ask before each lookup (final review items) ----
    /** The chat's new summary. Pinning never changes its "last changed" time. */
    pin: (id, pinned) => invoke('chat_pin', { id, pinned }),
    /**
     * Writes an export into <app data>/exports: format 'json' (the chat file itself, no text)
     * or 'markdown' (the page's text). { path, folder, name, bytes, text }. With `choose` (S3)
     * the core opens the system folder dialog first; { cancelled: true } if it was closed.
     */
    exportChat: (id, format, text, choose = false) => invoke('chat_export', {
      id, format, ...(text === undefined ? {} : { text }), ...(choose ? { choose: true } : {}),
    }),
    /** Shows one of Observatory's own folders (here: the exports folder) in Explorer. */
    openFolder: (path) => invoke('open_folder', { path }),
    /** The exact /api/chat bodies behind a reply, images as placeholders (see the contract). */
    requestBody: (chatId, messageId) => invoke('chat_request_body', { chatId, messageId }),
    /**
     * Answers a paused lookup; false when nothing was waiting (already answered or timed out).
     * `scope` (S2b): 'once', 'chat' or 'always' ("always" shows a native confirmation first).
     */
    lookupAnswer: (chatId, lookupId, allow, scope = 'once') =>
      invoke('chat_lookup_answer', { chatId, lookupId, allow, scope }),
    /**
     * H2: undoes one change (`step`) of a reply, or all of its changes (`step` null), newest
     * first. { undone: [step], refused: [{ step, reason }], steps, message } — `message` is the
     * reply with its changes marked. Rust refuses a step whose file changed since.
     */
    undo: (chatId, messageId, step = null) => invoke('chat_undo', { chatId, messageId, step }),
    // ---- context and compaction (S5, D15) ----
    /**
     * The pre-send estimate for the context meter: { model, estimate: { tokens, reserve,
     * effective, source, trained, level, method, charsPerToken, parts }, summaries, excluded,
     * messages, lastReply, warnPct }. Sends nothing to the model. chatId null = a new chat.
     */
    estimate: ({ chatId, model, draft = '', attachments = [], knowledge = null }) =>
      invoke('chat_estimate', { chatId, model, draft, attachments, knowledge }),
    // ---- S16: knowledge collections ----
    /** Saves which collections a chat may search ([] turns it off). Resolves the saved ids. */
    knowledgeSet: (chatId, collections) => invoke('chat_knowledge_set', { chatId, collections }),
    /** How each passage a reply used compares with its source now: 'same', 'changed', … */
    knowledgeUsed: (chatId, messageId) => invoke('chat_knowledge_used', { chatId, messageId }),
    // ---- H7: memory ("Remember this") ----
    /** Where a note from this chat may be saved: [{ id, name, folder }], [] when nothing is on. */
    memoryTargets: (chatId) => invoke('memory_targets', { chatId }),
    /** { scope, title, body, chatId, messageId }: saves it with the reply it came from. */
    memorySave: (note) => invoke('memory_save', { note }),
    /** Writes a summary of whole turns firstId..lastId for review; nothing is saved. chat_stop cancels. */
    /** `destination`: 'local' or the other computer's address the dialog named (H8). */
    summarise: ({ chatId, firstId, lastId, model, destination }) => invoke('chat_summarise', { chatId, firstId, lastId, model, destination }),
    compactNow: (chatId, model) => invoke('chat_compact_now', { chatId, model }),
    /** Saves a reviewed summary: { summaries (stored), active }. The messages are not changed. */
    summarySave: ({ chatId, firstId, lastId, text, model }) =>
      invoke('chat_summary_save', { chatId, firstId, lastId, text, model }),
    /** Undo: removes a summary, so the original messages are sent again. { summaries, active }. */
    summaryRemove: (chatId, summaryId) => invoke('chat_summary_remove', { chatId, summaryId }),
  };
}
