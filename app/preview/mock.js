// Preview-only stand-in for the Tauri bridge (see bundle.py).
// MODE: 'live' | 'empty' | 'nogpu', optionally with flags joined by '+':
//   '15'    open the Monitor on the 15-minute window (the mock session is 10 min old)
//   'fit'   zoom the CPU and Memory charts to their readings
//   'hover' put the pointer on the CPU chart and focus nothing (shows the shared crosshair)
// Keep the shapes identical to SampleDto / HistoryDto in app/src-tauri/src/telemetry_bridge.rs.
//
// Chat (route "chat"; shapes from docs/architecture/2026-12-09-phase2c-chat-contract.md).
// Any mode shows sample chats spread over Today / Yesterday / Previous 7 and 30 days / older,
// except these modes:
//   'chatempty'  no chats at all (empty list and empty state)
//   'offline'    Ollama unreachable (chat_models reachable: false)
//   'nomodels'   Ollama running with nothing installed
// and these flags:
//   'open'     open the newest chat (finished replies with reasoning, Markdown and stats)
//   'send'     send a question in a new chat and play the whole scripted stream
//   'mid'      as 'send', but the stream halts mid-answer (a mid-stream screenshot)
//   'think'    as 'send', but the stream halts while the model is still reasoning
//   'error'    as 'send', but the reply ends with an error
//   'stop'     as 'mid', then press Stop (the partial reply is kept as stopped)
//   'reject'   as 'send', but chat_send refuses (the question goes back into the box)
//   'edit'     with 'open': open the editor on the last question
//   'search'   type "rust" into the chat search
//   'rename'   open the rename dialog for the newest chat
//   'delete'   open the delete confirmation for the newest chat
//   'scroll'   with 'open': scroll up (shows "Latest")
//   'palette'  open the Ctrl+K palette and type "chat" (any route)
//   'meter'    the newest chat's last reply used 82 % of its context (amber meter, 75 % banner)
//   'busy'     the newest chat has a reply still being written elsewhere (with 'open')
//   'reasoning'  Settings has "Show reasoning" on (off by default, as in LOCAL)
//   'thinkon'  thinking is switched on for qwen3:8b
//   'linkmenu' with 'open': right-click the first link in a reply
//
// Settings (route "settings"; shapes from the 2d-1 section of the contract):
//   'light' / 'dark'   the saved theme (default: system)
//   'smodel' / 'sgen' / 'sui'   open the Model, Generation or Interface tab (default: General)
//   'prompt'   custom instructions already saved
//   'changed'  qwen3:8b has temperature 0.5 and num_ctx 16384 saved (changed dots, context warning)
(() => {
  const [MODE, ...FLAGS] = (window.__MOCK_MODE__ || 'live').split('+');
  const has = (f) => FLAGS.includes(f);
  const HOUR = 3600e3, DAY = 24 * HOUR;
  const now = Date.now();
  const iso = (ms) => new Date(ms).toISOString();
  let seq = 0;
  const hex = (n) => seq.toString(16).padStart(n, 'a');
  const chatId = () => { seq += 1; return hex(24); };
  const msgId = () => { seq += 1; return hex(16); };
  const MODELS = [
    { name: 'qwen3:8b', size_bytes: 5.2e9, family: 'qwen3', parameter_size: '8.2B', quantization: 'Q4_K_M' },
    { name: 'llama3.2:3b', size_bytes: 2.0e9, family: 'llama', parameter_size: '3.2B', quantization: 'Q4_K_M' },
    { name: 'gemma3:12b', size_bytes: 8.1e9, family: 'gemma3', parameter_size: '12.2B', quantization: 'Q4_K_M' },
  ];
  const ANSWER = [
    '## Ownership in one picture\n\n',
    'Every value in Rust has **one owner**. When the owner goes out of scope, the value is *dropped* and its memory is freed.\n\n',
    '- Moving a value hands ownership over\n',
    '- Borrowing with `&` lends it without giving it away\n',
    '- `&mut` lends it for changing, one borrower at a time\n\n',
    '```rust\nfn main() {\n    let s = String::from("hi");\n    let t = s;          // moved: s can no longer be used\n    println!("{t}");\n}\n```\n\n',
    '| Kind | Who can read | Who can change |\n|---|---|---|\n| Owner | the owner | the owner |\n| `&T` | many borrowers | nobody |\n| `&mut T` | one borrower | that borrower |\n\n',
    'More in [the Rust book](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html). ',
    'A link like <javascript:alert(1)> or [this](javascript:alert(1)) stays plain text.',
  ].join('');
  const THINKING = 'The user wants ownership explained simply. Start with the one-owner rule, then moves, '
    + 'then borrowing. A short code sample shows a move; a table compares owner, shared and mutable borrows. '
    + 'Keep it short and link the book for the details.';
  const STATS = (out, ms) => ({ doneReason: 'stop', promptTokens: 412, outputTokens: out, totalMs: ms, evalMs: Math.round(ms * 0.82),
    loadMs: 210, promptEvalMs: 95, contextLimit: 8192 });
  const user = (content, at) => ({ id: msgId(), role: 'user', content, createdAt: iso(at) });
  const reply = (content, at, extra = {}) => ({ id: msgId(), role: 'assistant', content, thinking: '', model: 'qwen3:8b', think: true,
    createdAt: iso(at), stopped: false, error: null, stats: STATS(Math.round(content.length / 4), 4200), ...extra });
  const chat = (title, ago, messages) => ({ id: chatId(), title, titleSetByUser: false, model: 'qwen3:8b',
    createdAt: iso(now - ago - 600e3), updatedAt: iso(now - ago), messages });

  // ---- settings (settings_get / settings_save / settings_save_model) ----
  try {
    const tab = has('smodel') ? 'model' : has('sgen') ? 'generation' : has('sui') ? 'interface' : 'general';
    localStorage.setItem('settings.tab', tab);
    localStorage.removeItem('observatory.theme');
  } catch { /* preview only */ }
  const settings = {
    theme: has('light') ? 'light' : has('dark') ? 'dark' : 'system',
    systemPrompt: has('prompt') ? 'Answer in British English. Keep replies short unless I ask for detail.' : '',
    showReasoning: has('reasoning'),
    model: 'qwen3:8b',
    mode: 'chat', allowedFolders: [], maxLookups: 10,
    skills: { enabled: [], disabled: [], pinned: [] },
    perModel: {
      ...(has('thinkon') || has('changed') ? { 'qwen3:8b': {
        ...(has('changed') ? { options: { temperature: 0.5, num_ctx: 16384 } } : {}),
        think: has('thinkon') } } : {}),
    },
  };
  const DETAILS = {
    'qwen3:8b': { name: 'qwen3:8b', family: 'qwen3', parameterSize: '8.2B', quantization: 'Q4_K_M', format: 'gguf', maxContext: 40960,
      configuredContext: 8192, parameters: { temperature: 0.6, top_p: 0.95, top_k: 20, repeat_penalty: 1 },
      capabilities: ['completion', 'tools', 'thinking'], vision: false, tools: true, thinking: true, knownSha256: null,
      contextBudget: 12288, cardDefaults: null, note: null },
    'llama3.2:3b': { name: 'llama3.2:3b', family: 'llama', parameterSize: '3.2B', quantization: 'Q4_K_M', format: 'gguf', maxContext: 131072,
      configuredContext: null, parameters: {}, capabilities: ['completion', 'tools'], vision: false, tools: true, thinking: false,
      knownSha256: null, contextBudget: null, cardDefaults: null, note: null },
    'gemma3:12b': { name: 'gemma3:12b', family: 'gemma3', parameterSize: '12.2B', quantization: 'Q4_K_M', format: 'gguf', maxContext: 131072,
      configuredContext: null, parameters: {}, capabilities: ['completion', 'vision'], vision: true, tools: false, thinking: false,
      knownSha256: null, contextBudget: null, cardDefaults: { temperature: 1, top_p: 0.95, top_k: 64 },
      note: 'Gemma models follow the system prompt loosely; put key rules in your message too.' },
  };
  let loadedModels = MODE === 'offline' ? [] : [
    { name: 'qwen3:8b', size: 6.1e9, sizeVram: 6.1e9, contextLength: 8192, expiresAt: iso(now + 4 * 60e3) },
    { name: 'llama3.2:3b', size: 2.9e9, sizeVram: 2.9e9, contextLength: 4096, expiresAt: iso(now + 2 * 60e3) },
  ];
  const clone = () => structuredClone(settings);
  function saveSettings(changes) {
    for (const [k, v] of Object.entries(changes ?? {})) {
      if (!['theme', 'systemPrompt', 'showReasoning', 'model', 'mode', 'maxLookups'].includes(k)) return reject(`Unknown field: ${k}`);
      settings[k] = v;
    }
    return clone();
  }
  function saveModel({ model, think, options, reset }) {
    const prefs = { ...(settings.perModel[model] ?? {}) };
    if (reset) delete prefs.options;
    if (options) {
      const o = { ...(prefs.options ?? {}) };
      for (const [k, v] of Object.entries(options)) { if (v === null) delete o[k]; else o[k] = v; }
      prefs.options = o;
      if (!Object.keys(o).length) delete prefs.options;
    }
    if (typeof think === 'boolean') prefs.think = think;
    settings.perModel[model] = prefs;
    return clone();
  }

  const store = new Map();
  const add = (c) => store.set(c.id, c);
  if (MODE !== 'chatempty') {
    const t = now - 20 * 60e3;
    const last = has('meter') ? { ...STATS(310, 4100), promptTokens: 6410 } : STATS(61, 1890);
    add(chat('Rust ownership, explained simply', 20 * 60e3, [
      user('Explain Rust ownership simply, with a tiny example.', t - 60e3),
      reply(ANSWER, t - 50e3, { thinking: THINKING, stats: { ...STATS(268, 6340), timeToFirstTokenMs: 380 } }),
      user('And what happens when I clone instead?', t - 30e3),
      reply('Then you get a **second, independent copy**. Both `s` and its clone stay usable, at the cost of copying the data:\n\n'
        + '```rust\nlet s = String::from("hi");\nlet t = s.clone();\nprintln!("{s} {t}");\n```', t - 20e3, { stats: last }),
      ...(has('busy') ? [user('Now show me a borrow that fails to compile.', t - 5e3)] : []),
    ]));
    add(chat('Short friendly email to the landlord', 3 * HOUR, [
      user('Help me write a short, friendly email asking when the boiler will be fixed.', now - 3 * HOUR - 60e3),
      reply('Hi Sam,\n\nHope you are well. Could you let me know when the boiler repair is planned?', now - 3 * HOUR, { stopped: true, stats: null }),
    ]));
    add(chat('Weekend project ideas', DAY + 2 * HOUR, [user('Give me three ideas for a weekend project', now - DAY - 2 * HOUR)]));
    add(chat('Why the sky is blue', 3 * DAY, [
      user('Why is the sky blue?', now - 3 * DAY),
      reply('', now - 3 * DAY + 2000, { error: "Ollama stopped responding. Check that it's running, then try again.", stats: null }),
    ]));
    add(chat('Sourdough starter schedule', 5 * DAY, [user('Plan a sourdough starter schedule', now - 5 * DAY)]));
    add(chat('Rust lifetimes and the borrow checker, with a very long title that has to be cut', 12 * DAY, [user('Lifetimes?', now - 12 * DAY)]));
    add(chat('Trip packing list', 45 * DAY, [user('Packing list for 4 days in Lisbon', now - 45 * DAY)]));
    add(chat('Budget spreadsheet formulas', 80 * DAY, [user('SUMIFS help', now - 80 * DAY)]));
  }

  const summary = (c, snippet = null) => ({ id: c.id, title: c.title, model: c.model, updated_at: c.updatedAt, created_at: c.createdAt,
    message_count: c.messages.length, snippet });
  const sorted = () => [...store.values()].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
  const running = new Map(); // chat id → { cancel() }

  class Channel {
    constructor() { this.onmessage = null; }
  }

  // Plays the scripted stream on `ch`: start, reasoning, Markdown text, turn_finished, saved.
  function play(c, ch, { userMessage, replacedId }) {
    const assistantId = msgId();
    const events = [{ type: 'start', chat: summary(c), userMessage, replacedId, assistantId }, { type: 'turn_started' }];
    for (const part of THINKING.match(/.{1,24}/gs)) events.push({ type: 'reasoning_delta', text: part });
    const halt = has('think') ? events.length : null;
    const chunks = ANSWER.match(/[\s\S]{1,18}/g);
    chunks.forEach((text, i) => {
      events.push({ type: 'text_delta', text });
      if (i === Math.floor(chunks.length * 0.62)) events.push({ type: 'halt-mid' });
    });
    let i = 0;
    let content = '';
    let thinking = '';
    let cancelled = false;
    let timer = 0;
    const finish = (reason, error = null) => {
      running.delete(c.id);
      const stats = { done_reason: reason === 'cancelled' ? null : 'stop', prompt_tokens: 412, output_tokens: Math.round(content.length / 4),
        total_ms: 6340, load_ms: 210, prompt_eval_ms: 95, eval_ms: 5200, time_to_first_token_ms: 380,
        decode_tokens_per_sec: content.length / 4 / 5.2 };
      if (error) ch.onmessage({ type: 'error', message: error, retryable: false });
      ch.onmessage({ type: 'turn_finished', reason, stats });
      const message = { id: assistantId, role: 'assistant', content, thinking, model: c.model, think: true, createdAt: iso(Date.now()),
        stopped: reason === 'cancelled', error, stats: reason === 'cancelled' ? null : { doneReason: 'stop', promptTokens: 412,
          outputTokens: stats.output_tokens, totalMs: 6340, evalMs: 5200, contextLimit: 8192 } };
      c.messages.push(message);
      c.updatedAt = iso(Date.now());
      setTimeout(() => ch.onmessage({ type: 'saved', message, chat: summary(c) }), 20);
    };
    // Several events per tick, so a screenshot taken soon after load already shows the state;
    // streams that do not halt are delivered in one go.
    const BURST = ['mid', 'think', 'stop'].some(has) ? 6 : 10000;
    const step = (burst = BURST) => {
      if (cancelled) return finish('cancelled');
      if (i >= events.length) return finish(has('error') ? 'failed' : 'completed', has('error')
        ? 'The model ran out of memory (CUDA error: out of memory). Close other GPU programs or pick a smaller model.' : null);
      if (i === halt) return;
      const ev = events[i++];
      if (ev.type === 'halt-mid') {
        if (has('mid') || has('stop')) {
          if (has('stop')) setTimeout(() => document.querySelector('#chat-send')?.click(), 0);
          return; // hangs here until stopped
        }
        return step(burst);
      }
      if (ev.type === 'text_delta') content += ev.text;
      if (ev.type === 'reasoning_delta') thinking += ev.text;
      ch.onmessage(ev);
      if (burst > 1) return step(burst - 1);
      timer = setTimeout(step, 1);
    };
    running.set(c.id, { cancel() { cancelled = true; clearTimeout(timer); step(); } });
    setTimeout(step, 1);
  }

  const reject = (msg) => Promise.reject(msg);

  async function invoke(cmd, a = {}) {
    switch (cmd) {
      case 'chat_models':
        if (MODE === 'offline') return { reachable: false, version: null, models: [], error: 'Connection refused at http://127.0.0.1:11434' };
        return { reachable: true, version: '0.12.3', models: MODE === 'nomodels' ? [] : MODELS, error: null };
      case 'chats_list': {
        const q = (a.query ?? '').trim().toLowerCase();
        if (!q) return sorted().map((c) => summary(c));
        return sorted().flatMap((c) => {
          const m = c.messages.find((x) => x.content.toLowerCase().includes(q));
          if (!c.title.toLowerCase().includes(q) && !m) return [];
          const at = m ? m.content.toLowerCase().indexOf(q) : -1;
          return [summary(c, m ? m.content.slice(Math.max(0, at - 40), at + q.length + 40) : null)];
        });
      }
      case 'chat_get': {
        const c = store.get(a.id);
        // 'busy': the newest chat stays busy (a reply started before a reload); the page polls.
        const busy = Boolean(c) && (running.has(c.id) || (has('busy') && c === sorted()[0]));
        return { chat: c ? structuredClone(c) : null, busy };
      }
      case 'settings_get': return clone();
      case 'settings_save': return saveSettings(a.changes);
      case 'settings_save_model': return saveModel(a.prefs ?? {});
      case 'models_details':
        if (MODE === 'offline') return reject("Couldn't reach Ollama. Start Ollama, then try again.");
        return DETAILS[a.name] ? structuredClone(DETAILS[a.name]) : reject(`Model not found: ${a.name}`);
      case 'models_loaded':
        if (MODE === 'offline') return reject("Couldn't reach Ollama. Start Ollama, then try again.");
        return structuredClone(loadedModels);
      case 'models_unload':
        loadedModels = loadedModels.filter((m) => m.name !== a.name);
        return true;
      case 'open_external': return null;
      case 'selftest_mode': return { enabled: false, chat: false, prompt: null, model: null };
      case 'app_info': return { version: '0.0.1', log_dir: 'C:\Users\you\AppData\Roaming\local.observatory.app\logs' };
      case 'log_ui_error': return null;
      case 'chat_rename': {
        const c = store.get(a.id);
        if (!c) return reject('That chat no longer exists.');
        c.title = a.title; c.titleSetByUser = true;
        return summary(c);
      }
      case 'chat_delete': running.get(a.id)?.cancel(); return store.delete(a.id);
      case 'chat_stop': { const r = running.get(a.chatId); r?.cancel(); return Boolean(r); }
      case 'chat_send': case 'chat_edit': case 'chat_regenerate': {
        if (has('reject')) return reject('No such model: qwen3:8b. Pick another model or install it with "ollama pull qwen3:8b".');
        let c = a.chatId ? store.get(a.chatId) : null;
        if (a.chatId && !c) return reject('That chat no longer exists.');
        if (c && running.has(c.id)) return reject('A reply is already being written in this chat.');
        if (!c) {
          const title = a.content.replace(/\s+/g, ' ').trim();
          c = chat(title.length > 60 ? `${title.slice(0, 57)}...` : title, 0, []);
          add(c);
        }
        c.model = a.model;
        let userMessage = null;
        let replacedId = null;
        if (cmd === 'chat_edit') {
          const i = c.messages.findIndex((m) => m.id === a.messageId);
          replacedId = c.messages[i + 1]?.id ?? null;
          c.messages.splice(i);
        }
        if (cmd === 'chat_regenerate') {
          if (c.messages.at(-1)?.role === 'assistant') c.messages.pop();
        } else {
          userMessage = user(a.content, Date.now());
          c.messages.push(userMessage);
        }
        c.updatedAt = iso(Date.now());
        play(c, a.onEvent, { userMessage, replacedId });
        return null;
      }
      default: return null;
    }
  }

  // Drives the page like a person would, after it has started.
  function autoplay() {
    const later = (ms, fn) => setTimeout(fn, ms);
    const first = () => document.querySelector('.chat-item .chat-open');
    if (has('open')) later(40, () => first()?.click());
    if (has('open') && has('edit')) later(120, () => [...document.querySelectorAll('.msg-user .icon-btn[aria-label="Edit"]')].find((b) => !b.hidden)?.click());
    if (has('open') && has('scroll')) later(160, () => { document.querySelector('#chat-scroll').scrollTop = 0; });
    if (has('search')) later(40, () => { const s = document.querySelector('#chat-search'); s.value = 'rust';
      s.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); });
    if (has('palette')) {
      later(40, () => {
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true }));
        const input = document.querySelector('#palette-input');
        input.value = 'chat';
        input.dispatchEvent(new Event('input'));
      });
    }
    if (has('open') && has('linkmenu')) {
      later(140, () => {
        const link = document.querySelector('.chat-scroll a.md-link');
        if (!link) return;
        const r = link.getBoundingClientRect();
        link.dispatchEvent(new MouseEvent('contextmenu', { clientX: r.left + 10, clientY: r.bottom + 2, bubbles: true, cancelable: true }));
      });
    }
    if (has('rename')) later(60, () => document.querySelector('.chat-item .icon-btn')?.click());
    if (has('delete')) later(60, () => document.querySelector('.chat-item .icon-btn.danger')?.click());
    if (['send', 'mid', 'think', 'error', 'stop', 'reject'].some(has)) {
      later(25, () => {
        const input = document.querySelector('#chat-input');
        input.value = 'Explain Rust ownership simply, with a tiny example.';
        input.dispatchEvent(new Event('input'));
        document.querySelector('#chat-send').click();
      });
    }
  }

  window.__CHAT_MOCK__ = { invoke, Channel, autoplay };
})();

(() => {
  const [MODE, ...FLAGS] = (window.__MOCK_MODE__ || 'live').split('+');
  const GIB = 1024 ** 3, MIB = 1024 ** 2;
  const SESSION_SECS = 600;
  try {
    localStorage.setItem('monitor.windowSecs', FLAGS.includes('15') ? '900' : '300');
    localStorage.setItem('monitor.fitCharts', JSON.stringify(FLAGS.includes('fit') ? ['chart-cpu', 'chart-ram'] : []));
  } catch { /* preview only */ }
  // Deterministic jitter so renders are repeatable.
  const noise = (a) => Math.sin(a * 12.9898) * 43758.5453 % 1;
  const pts = (windowSecs, f) => {
    if (MODE === 'empty') return [];
    const n = Math.min(windowSecs, SESSION_SECS) * 2;
    return Array.from({ length: n }, (_, i) => {
      const age = (n - 1 - i) * 0.5 + 0.2;
      return [age, (age > 150 && age < 160) ? null : Math.max(0, Math.min(100, f(age)))];
    });
  };
  const gpu = MODE === 'nogpu'
    ? { state: 'unavailable', reason: 'nvidia-smi was not found. GPU telemetry needs an NVIDIA driver.', name: null, count: 0, source: 'nvidia-smi · NVML query loop (1 s)' }
    : { state: 'running', reason: null, name: 'NVIDIA GeForce RTX 3080', count: 1, utilization_percent: 64, memory_used_bytes: 7420 * MIB,
        memory_total_bytes: 10240 * MIB, temperature_c: 66.2, power_watts: 241.7, source: 'nvidia-smi · NVML query loop (1 s)' };
  const sample = () => ({ cpu_percent: 23.4, memory_used_bytes: 16.2 * GIB, memory_total_bytes: 31.9 * GIB, age_ms: 120,
    cpu_source: 'sysinfo 0.37 · Windows PDH (100 − % Idle Time)', memory_source: 'sysinfo 0.37 · GlobalMemoryStatusEx (total − available)', gpu });
  const history = (w) => ({ window_secs: w,
    cpu: pts(w, (a) => 18 + 8 * Math.sin(a / 40) + 10 * noise(a) + (a > 300 && a < 306 ? 55 : 0)),
    ram: pts(w, (a) => 50.5 + 0.8 * Math.sin(a / 80) + 0.15 * noise(a)),
    gpu: MODE === 'nogpu' ? [] : pts(w, (a) => a < 90 ? 55 + 30 * Math.abs(Math.sin(a / 5)) + 8 * noise(a) : 3 + 2 * noise(a)),
    vram: MODE === 'nogpu' ? [] : pts(w, (a) => a < 95 ? 72.5 : 17.6) });
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => cmd === 'telemetry_snapshot' ? sample()
        : cmd === 'telemetry_history' ? history(args?.windowSecs ?? 300)
        : window.__CHAT_MOCK__.invoke(cmd, args),
      Channel: window.__CHAT_MOCK__.Channel,
    },
    event: { listen: async () => () => {} },
  };
  window.__CHAT_MOCK__.autoplay();
  if (FLAGS.includes('hover')) {
    // After the first history render, point at ~38 % across the CPU chart.
    setTimeout(() => {
      const svg = document.querySelector('#chart-cpu svg');
      if (!svg) return;
      const r = svg.getBoundingClientRect();
      svg.dispatchEvent(new PointerEvent('pointermove', { clientX: r.left + r.width * 0.38, clientY: r.top + 40, bubbles: true }));
    }, 30);
  }
})();
