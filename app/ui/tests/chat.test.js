// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// The Chat page's DOM-free parts: Markdown parsing, list grouping, stats, the stream reducer.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { parseMarkdown, parseInline, safeHref } from '../js/chat/markdown.js';
import {
  groupLabel, groupChats, summaryTime, normalizeStats, statsLine, seconds, rate, chooseModel,
  modelLabel, selectedModelBlocker, modelTitle, remoteCodingNotice, sizeLabel, lastIndexOfRole, errorText, resultsLabel,
  historyChoiceAsk, resendFilesAsk, modelsFromReply,
} from '../js/chat/chatfmt.js';
import { summaryDestination } from '../js/chat/compactfmt.js';
import { newTurn, applyEvent, isLive, liveMessage, measuredFirstToken, liveStatusText } from '../js/chat/stream.js';

// ---- Markdown ------------------------------------------------------------------------------

test('links: only http(s), never javascript:, data:, mailto: or relative', () => {
  assert.equal(safeHref('https://example.com/a?b=1'), 'https://example.com/a?b=1');
  assert.equal(safeHref('http://localhost:11434'), 'http://localhost:11434/');
  for (const bad of ['javascript:alert(1)', 'JAVASCRIPT:alert(1)', 'data:text/html,hi', 'mailto:a@b.c',
    '/etc/passwd', '../x', 'java\tscript:alert(1)', ' https://a.b/ c', 'file:///C:/x', '']) {
    assert.equal(safeHref(bad), null, bad);
  }
  const words = parseInline('[click](javascript:alert(1)) and <javascript:alert(1)>');
  assert.ok(words.every((n) => n.type === 'text'), 'unsafe links keep their words as plain text');
  assert.equal(words.map((n) => n.text).join(''), 'click and <javascript:alert(1)>');
});

test('links and bare URLs become link nodes; images are references, never loaded', () => {
  const [link] = parseInline('[the book](https://doc.rust-lang.org/book/)');
  assert.equal(link.type, 'link');
  assert.equal(link.href, 'https://doc.rust-lang.org/book/');
  const bare = parseInline('see https://example.com/x.');
  assert.equal(bare[1].type, 'link');
  assert.equal(bare[1].href, 'https://example.com/x', 'trailing punctuation is not part of the URL');
  const [img] = parseInline('![a cat](https://example.com/cat.png)');
  assert.equal(img.type, 'image');
  assert.equal(img.alt, 'a cat');
});

test('raw HTML stays literal text', () => {
  const [p] = parseMarkdown('<img src=x onerror=alert(1)> <script>alert(1)</script>');
  assert.equal(p.type, 'paragraph');
  assert.deepEqual(p.children, [{ type: 'text', text: '<img src=x onerror=alert(1)> <script>alert(1)</script>' }]);
});

test('blocks: heading, list, code, table, quote', () => {
  const blocks = parseMarkdown([
    '## Title', '', '- one', '- two', '  - nested', '', '```rust', 'let x = 1;', '```', '',
    '| A | B |', '|---|--:|', '| 1 | `2` |', '', '> quoted',
  ].join('\n'));
  assert.deepEqual(blocks.map((b) => b.type), ['heading', 'list', 'code', 'table', 'quote']);
  assert.equal(blocks[0].level, 2);
  assert.deepEqual(blocks[1].items.map((i) => i.level), [0, 0, 1]);
  assert.equal(blocks[2].lang, 'rust');
  assert.equal(blocks[2].text, 'let x = 1;');
  assert.equal(blocks[2].open, false);
  assert.deepEqual(blocks[3].align, [null, 'right']);
  assert.equal(blocks[3].rows[0][1][0].type, 'code');
});

test('a code fence still being streamed shows as an open code block', () => {
  const [code] = parseMarkdown('```py\nprint(1)\npri');
  assert.equal(code.type, 'code');
  assert.equal(code.open, true);
  assert.equal(code.text, 'print(1)\npri');
});

test('streaming prefixes parse to stable earlier blocks (live renderer rebuilds only the tail)', () => {
  const full = '# A\n\nfirst paragraph\n\n- x\n- y\n\n```js\nlet a = 1;\n```\n\nlast words';
  const final = parseMarkdown(full).map((b) => JSON.stringify(b));
  // Once a block is followed by a blank line and more text, its parse never changes again.
  for (let n = 1; n <= full.length; n++) {
    const blocks = parseMarkdown(full.slice(0, n)).map((b) => JSON.stringify(b));
    for (let i = 0; i < blocks.length - 1; i++) {
      if (i < final.length - 1 && blocks.length > i + 1) {
        // Blocks before the last one being written must already be final, except a list that
        // the next line may still extend.
        const parsed = JSON.parse(blocks[i]);
        if (parsed.type !== 'list') assert.equal(blocks[i], final[i], `prefix ${n}, block ${i}`);
      }
    }
  }
});

// ---- Chat list and stats ---------------------------------------------------------------------

const NOW = new Date(2026, 11, 9, 14, 30); // 9 Dec 2026, 14:30 local time
const at = (days, hours = 0) => new Date(2026, 11, 9 - days, 14 - hours).toISOString();

test('chat list groups follow LOCAL: Today, Yesterday, 7 days, 30 days, then the month', () => {
  assert.equal(groupLabel(at(0, 14), NOW), 'Today', 'just after midnight is still today');
  assert.equal(groupLabel(at(0, -5), NOW), 'Today', 'clock skew into the future counts as today');
  assert.equal(groupLabel(at(1), NOW), 'Yesterday');
  assert.equal(groupLabel(at(0, 15), NOW), 'Yesterday', '23:30 the day before');
  assert.equal(groupLabel(at(2), NOW), 'Previous 7 days');
  assert.equal(groupLabel(at(6), NOW), 'Previous 7 days');
  assert.equal(groupLabel(at(7), NOW), 'Previous 30 days');
  assert.equal(groupLabel(at(29), NOW), 'Previous 30 days');
  assert.equal(groupLabel(at(30), NOW), 'November 2026');
  assert.equal(groupLabel(new Date(2025, 0, 3).toISOString(), NOW), 'January 2025');
  assert.equal(groupLabel('not a date', NOW), 'Today');
});

test('groupChats keeps the newest-first order and merges runs', () => {
  const list = [at(0), at(0, 2), at(1), at(3), at(40)].map((t, i) => ({ id: String(i), updated_at: t }));
  const groups = groupChats(list, NOW);
  assert.deepEqual(groups.map((g) => g.label), ['Today', 'Yesterday', 'Previous 7 days', 'October 2026']);
  assert.deepEqual(groups[0].chats.map((c) => c.id), ['0', '1']);
  assert.deepEqual(groupChats([], NOW), []);
  assert.equal(summaryTime({ updatedAt: 'x' }), 'x', 'camelCase is accepted too');
  assert.equal(resultsLabel(1), '1 result');
  assert.equal(resultsLabel(3), '3 results');
});

test('stats: stored camelCase and live snake_case read the same', () => {
  const stored = normalizeStats({ promptTokens: 412, outputTokens: 200, totalMs: 6340, evalMs: 5000, doneReason: 'stop', contextLimit: 8192 });
  const live = normalizeStats({ prompt_tokens: 412, output_tokens: 200, total_ms: 6340, eval_ms: 5000, done_reason: 'stop',
    time_to_first_token_ms: 380, decode_tokens_per_sec: 40 });
  assert.equal(stored.tokensPerSec, 40, 'derived from tokens and eval time');
  assert.equal(live.tokensPerSec, 40);
  assert.equal(live.firstTokenMs, 380);
  assert.equal(stored.firstTokenMs, null, 'missing stays null, never 0');
  assert.equal(normalizeStats(null), null);
});

test('stats line: model · tokens · time · speed · first token, with LOCAL\'s length note', () => {
  const msg = { model: 'qwen3:8b', stats: { outputTokens: 1234, totalMs: 6340, evalMs: 30000, promptTokens: 412, contextLimit: 8192 } };
  const { text, title } = statsLine(msg, { firstTokenMs: 380 });
  assert.equal(text, 'qwen3:8b · 1,234 tokens · 6.3 s · 41 tok/s · first token 0.4 s');
  assert.match(title, /Prompt: 412 tokens of 8,192 context/);
  assert.match(title, /Time to first token: 0.4 s/);
  assert.equal(statsLine({ model: 'm', stats: { doneReason: 'length', outputTokens: 5 } }).text, 'm · 5 tokens · hit the length limit');
  assert.equal(statsLine({ model: 'm', stats: null }).text, 'm', 'a stopped reply has no stats');
  assert.equal(statsLine({}).text, '');
});

test('seconds and rate formatting', () => {
  assert.equal(seconds(420), '0.4 s');
  assert.equal(seconds(12_300), '12 s');
  assert.equal(seconds(75_000), '1 min 15 s');
  assert.equal(seconds(120_000), '2 min');
  assert.equal(seconds(null), null);
  assert.equal(seconds(-1), null);
  assert.equal(rate(8.26), '8.3 tok/s');
  assert.equal(rate(41.7), '42 tok/s');
  assert.equal(rate(0), null);
  assert.equal(rate(Infinity), null);
});

test('model picker keeps the chat selection or default when it is unavailable', () => {
  const models = [{ name: 'a' }, { name: 'b' }, { name: 'c' }];
  assert.equal(chooseModel(models, { chatModel: 'b', saved: 'c' }), 'b');
  assert.equal(chooseModel(models), 'a');
  const remote = { name: '@remote:deadbeef:m' };
  assert.equal(chooseModel([remote]), null);
  assert.equal(chooseModel([remote, ...models]), 'a');
  assert.match(selectedModelBlocker({ reachable: true, models: [remote] }, null), /Choose a model/);
  assert.equal(chooseModel(models, { chatModel: 'gone', saved: 'c' }), 'gone');
  assert.equal(chooseModel(models, { saved: 'gone' }), 'gone');
  assert.equal(chooseModel([], { saved: 'a' }), 'a');
  assert.equal(modelLabel({ name: 'qwen3:8b', parameter_size: '8.2B', quantization: 'Q4_K_M' }), 'qwen3:8b  ·  8.2B · Q4_K_M');
  assert.equal(modelLabel({ name: 'x', parameter_size: null, quantization: null }), 'x');
  assert.equal(sizeLabel(5.2e9), '4.8 GiB');
  assert.equal(sizeLabel(400e6), '381 MiB');
  assert.equal(sizeLabel(null), null);
});

test('helpers', () => {
  assert.equal(lastIndexOfRole([{ role: 'user' }, { role: 'assistant' }, { role: 'user' }, { role: 'assistant' }], 'user'), 2);
  assert.equal(lastIndexOfRole([], 'user'), -1);
  assert.equal(errorText('A reply is already being written in this chat'), 'A reply is already being written in this chat');
  assert.equal(errorText(new Error('boom')), 'boom');
});

// ---- Stream reducer --------------------------------------------------------------------------

const START = { type: 'start', chat: { id: 'c1', title: 'Hello' }, userMessage: { id: 'u1', role: 'user', content: 'hi' },
  replacedId: null, assistantId: 'a1' };

test('a full turn: start, reasoning, text, finished, saved', () => {
  const t = newTurn(1000);
  assert.equal(t.phase, 'waiting');
  assert.equal(liveStatusText(t), 'Waiting for the model');
  assert.ok(applyEvent(t, START, 1001).has('start'));
  assert.equal(t.chatId, 'c1');
  assert.equal(t.assistantId, 'a1');
  applyEvent(t, { type: 'turn_started' }, 1002);
  let c = applyEvent(t, { type: 'reasoning_delta', text: 'Let me think' }, 1380);
  assert.ok(c.has('thinking') && c.has('status'));
  assert.equal(t.phase, 'reasoning');
  assert.equal(measuredFirstToken(t), 380);
  c = applyEvent(t, { type: 'text_delta', text: 'Hel' }, 1500);
  assert.ok(c.has('text') && c.has('status'));
  c = applyEvent(t, { type: 'text_delta', text: 'lo' }, 1510);
  assert.deepEqual([...c], ['text'], 'later tokens only touch the text');
  assert.equal(t.content, 'Hello');
  assert.equal(t.thinking, 'Let me think');
  assert.equal(measuredFirstToken(t), 380, 'first token is measured once');
  assert.ok(isLive(t));
  c = applyEvent(t, { type: 'turn_finished', reason: 'completed', stats: { output_tokens: 2 } }, 1600);
  assert.ok(c.has('finished'));
  assert.equal(t.phase, 'finished');
  assert.ok(!isLive(t));
  const saved = { id: 'a1', role: 'assistant', content: 'Hello', stopped: false, error: null };
  assert.ok(applyEvent(t, { type: 'saved', message: saved, chat: { id: 'c1', title: 'Hello' } }).has('saved'));
  assert.equal(t.phase, 'saved');
  assert.equal(t.saved, saved);
});

test('retryable errors are a pause; others end the reply', () => {
  const t = newTurn();
  applyEvent(t, START);
  applyEvent(t, { type: 'error', message: 'Ollama is busy, retrying in 2 s', retryable: true });
  assert.equal(t.notice, 'Ollama is busy, retrying in 2 s');
  assert.equal(t.error, null);
  assert.equal(liveStatusText(t), 'Ollama is busy, retrying in 2 s');
  applyEvent(t, { type: 'text_delta', text: 'ok' });
  assert.equal(t.notice, null, 'text clears the notice');
  applyEvent(t, { type: 'error', message: 'out of memory', retryable: false });
  applyEvent(t, { type: 'turn_finished', reason: 'failed', stats: null });
  assert.equal(t.error, 'out of memory');
  assert.equal(liveMessage(t).error, 'out of memory');
});

test('a failed turn without an error event still says it failed; cancel keeps the text as stopped', () => {
  const failed = newTurn();
  applyEvent(failed, { type: 'turn_finished', reason: 'failed', stats: null });
  assert.equal(failed.error, 'The reply failed.');
  const stopped = newTurn();
  applyEvent(stopped, { type: 'text_delta', text: 'partial' });
  applyEvent(stopped, { type: 'turn_finished', reason: 'cancelled', stats: null });
  const m = liveMessage(stopped, { model: 'm', interrupted: true });
  assert.equal(m.stopped, true);
  assert.equal(m.content, 'partial');
  assert.equal(m.interrupted, true);
  assert.equal(liveStatusText(newTurn(), { stopping: true }), 'Stopping…');
});

test('unknown and empty events change nothing', () => {
  const t = newTurn();
  assert.equal(applyEvent(t, { type: 'tool_call', name: 'x', arguments: {} }).size, 0);
  assert.equal(applyEvent(t, { type: 'text_delta', text: '' }).size, 0);
  assert.equal(applyEvent(t, null).size, 0);
  assert.equal(t.phase, 'waiting');
});

// ---- Safety: no HTML-string APIs in the Chat page ---------------------------------------------

test('chat code never uses HTML-string APIs or inline styles', () => {
  const dir = fileURLToPath(new URL('../js/', import.meta.url));
  const files = [...readdirSync(`${dir}chat`).map((f) => `chat/${f}`), 'pages/chat.js'];
  for (const f of files) {
    const src = readFileSync(`${dir}${f}`, 'utf8');
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'", "setAttribute('href'"]) {
      assert.ok(!src.includes(bad), `${f} uses ${bad}`);
    }
  }
  const html = readFileSync(fileURLToPath(new URL('../index.html', import.meta.url)), 'utf8');
  assert.ok(!/\sstyle=/.test(html), 'index.html has an inline style attribute');
  assert.ok(!/<script(?![^>]*\ssrc=)[^>]*>/.test(html), 'index.html has an inline script');
});

test('model choices keep duplicate names distinct and keep an unavailable remote choice explicit', () => {
  const remote = '@remote:0123456789abcdef0123456789abcdef:example:latest';
  const localInfo = { name: 'example:latest', machine: 'This computer' };
  const remoteInfo = { name: remote, display_name: 'example:latest', machine: 'http://192.168.1.20:11434' };
  assert.equal(modelLabel(localInfo), 'example:latest · This computer');
  assert.equal(modelLabel(remoteInfo, { compact: true }), 'example:latest · http://192.168.1.20:11434');
  assert.equal(chooseModel([localInfo, remoteInfo], { chatModel: remote }), remote);
  assert.equal(chooseModel([localInfo], { chatModel: remote }), remote);
  assert.equal(chooseModel([remoteInfo], { chatModel: localInfo.name, saved: remote }), localInfo.name);
});

test('an unavailable model blocks all reply actions even when another machine is reachable', () => {
  const local = { name: 'same:latest' };
  const remote = { name: '@remote:deadbeef:same:latest' };
  for (const [missing, available] of [[local, remote], [remote, local]]) {
    const selected = chooseModel([available], { chatModel: missing.name, saved: available.name });
    assert.equal(selected, missing.name);
    assert.match(selectedModelBlocker({ reachable: true, models: [available] }, selected), /Choose an available model/);
    assert.equal(selectedModelBlocker({ reachable: true, models: [available] }, available.name), null);
  }
});

test('the remote picker discloses Coding workspace paths', () => {
  assert.match(modelTitle({ name: '@remote:deadbeef:same:latest' }), /full paths of the workspace folders you allowed/);
  assert.doesNotMatch(modelTitle({ name: 'same:latest' }), /workspace folders/);
  assert.match(remoteCodingNotice('@remote:deadbeef:same:latest'), /full paths of the workspace folders you allowed/);
  assert.equal(remoteCodingNotice('same:latest'), '');
});

test('a refusal over earlier messages for another computer becomes the history question', () => {
  const err = "This chat's earlier messages were for another computer. Choose whether to send them to http://192.168.1.20:11434 before this reply. (historyChoice 0123456789abcdef fedcba9876543210)";
  // The mark names the message and the connection the question is about.
  assert.deepEqual(historyChoiceAsk(err), {
    through: '0123456789abcdef', origin: 'http://192.168.1.20:11434', host: '192.168.1.20:11434', address: 'fedcba9876543210', summary: false,
  });
  // Summary provenance: Rust's wording for a summary saved on this PC is the same question.
  const summary = 'This chat has a summary saved on this PC that http://192.168.1.20:11434 has not seen. Choose whether to send them to http://192.168.1.20:11434 before this reply. (historyChoice 0123456789abcdef fedcba9876543210)';
  assert.deepEqual(historyChoiceAsk(summary), {
    through: '0123456789abcdef', origin: 'http://192.168.1.20:11434', host: '192.168.1.20:11434', address: 'fedcba9876543210', summary: true,
  });
  assert.deepEqual(historyChoiceAsk(new Error(err))?.through, '0123456789abcdef');
  // A connection with no lasting id has none in the mark (Rust then refuses every answer).
  assert.equal(historyChoiceAsk(err.replace(' fedcba9876543210', ''))?.address, null);
  assert.equal(historyChoiceAsk('Ollama is not running'), null);
  assert.equal(historyChoiceAsk('Bad (historyChoice ../../x)'), null);
});

test('H6: a refusal over the files of a question names every file and the computer', () => {
  // As Rust's files_refusal writes it: the names only in the mark, as a JSON list.
  const refusal = (names, address = ' fedcba9876543210') => "This message's files were for another computer. Choose whether to send them to "
    + `http://192.168.1.20:11434 too. (resendFiles 0123456789abcdef${address} ${JSON.stringify(names)})`;
  const err = refusal(['notes.txt', 'plan', 'v2.pdf']);
  assert.deepEqual(resendFilesAsk(new Error(err)), {
    messageId: '0123456789abcdef', files: ['notes.txt', 'plan', 'v2.pdf'], origin: 'http://192.168.1.20:11434', host: '192.168.1.20:11434',
    address: 'fedcba9876543210',
  });
  // A comma, quotes, brackets, a fake mark or great length stay inside one name.
  const long = 'long name '.repeat(60) + '.txt';
  const tricky = ['a, b.txt', 'say "hi".txt', 'x]) (resendFiles ffffffffffffffff ["evil"]).txt', 'line\nbreak.txt', long];
  const ask = resendFilesAsk(refusal(tricky));
  assert.deepEqual(ask.files, tricky);
  assert.equal(ask.messageId, '0123456789abcdef');
  assert.equal(ask.origin, 'http://192.168.1.20:11434');
  assert.deepEqual(resendFilesAsk(refusal(['a, b.txt'], ''))?.files, ['a, b.txt']);
  assert.equal(resendFilesAsk(refusal(['a, b.txt'], ''))?.address, null);
  assert.equal(resendFilesAsk('Ollama is not running'), null);
  assert.equal(resendFilesAsk(err.replace('0123456789abcdef', '../x')), null);
  // Without a whole list of names there is nothing to answer for: no question, nothing sent.
  assert.equal(resendFilesAsk(err.replace(/ \[.*\]\)$/, ')')), null);
  assert.equal(resendFilesAsk(refusal([])), null);
  assert.equal(resendFilesAsk(refusal([1, 'a'])), null);
  assert.equal(resendFilesAsk(err.replace('"v2.pdf"]', '"v2.pdf"')), null);
});

test('H8: a summary names only the computer the model list has for the model now', () => {
  // The model list exactly as Rust sends it (a Rust test checks the same file).
  const reply = JSON.parse(readFileSync(new URL('./fixtures/chat-models-remote.json', import.meta.url), 'utf8'));
  const catalog = modelsFromReply(reply);
  const local = catalog.models.find((m) => !m.remote);
  const remote = catalog.models.find((m) => m.remote);
  // Rust's summarise_to compares the destination with the other computer's address.
  assert.deepEqual(summaryDestination(catalog, remote.name), { label: 'http://192.168.1.20:11434', destination: 'http://192.168.1.20:11434' });
  assert.deepEqual(summaryDestination(catalog, 'qwen3:8b'), { label: 'Ollama on this computer', destination: 'local' });
  // The other computer can't be listed now: no destination, never "this computer".
  assert.equal(summaryDestination({ reachable: true, models: [local] }, remote.name), null);
  assert.equal(summaryDestination({ reachable: true, models: [{ name: remote.name }] }, remote.name), null);
  assert.equal(summaryDestination({ reachable: false, models: [local] }, 'qwen3:8b'), null);
  assert.equal(summaryDestination(catalog, null), null);
});
