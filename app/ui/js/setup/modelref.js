// S8a: turns what the owner pastes into the name Ollama downloads. Accepted:
//   - an Ollama name: `qwen3:8b`, `library/qwen3:8b`, `huihui_ai/qwen3-abliterated:8b`;
//   - a link to an ollama.com page: `ollama.com/library/qwen3:8b`, `ollama.com/user/model`;
//   - a Hugging Face GGUF model: `hf.co/user/repo[:quant]`, a link to `huggingface.co/user/repo`
//     (with or without `/tree/main`, a query or a trailing slash), or a link to one `.gguf`
//     file (its quantisation is read from the file name).
// The result is checked with the same whitelist as the core (local_ai/names.rs), which checks
// it again before anything is sent to Ollama. Nothing here is ever given to a shell. Pure: runs
// under `node --test`.

export const MAX_NAME_CHARS = 200;

const REFUSED = 'That isn’t a model name Observatory can download. Use an Ollama name such as llama3.2:3b, or a Hugging Face model as hf.co/<user>/<repo>:<quant>.';
const CLOUD = 'Cloud models run on someone else’s computer, so Observatory never downloads or uses them.';

const LOWER = /^[a-z0-9][a-z0-9._-]*$/;
const ANY = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

function part(s, max, re) {
  return typeof s === 'string' && s.length > 0 && s.length <= max && re.test(s) && !s.includes('..') && !s.endsWith('.');
}

function withTag(s, nameOk) {
  const i = s.indexOf(':');
  if (i < 0) return nameOk(s);
  return nameOk(s.slice(0, i)) && part(s.slice(i + 1), 64, ANY);
}

/** The core's whitelist (local_ai/names.rs), for showing the result before it is sent. */
export function checkPullName(input) {
  const name = typeof input === 'string' ? input.trim() : '';
  if (!name || name.length > MAX_NAME_CHARS || !/^[\x00-\x7f]*$/.test(name)) return { ok: false, reason: REFUSED };
  const lower = name.toLowerCase();
  if (lower.endsWith('-cloud') || lower.endsWith(':cloud') || lower === 'cloud') return { ok: false, reason: CLOUD };
  for (const prefix of ['hf.co/', 'huggingface.co/']) {
    if (!name.startsWith(prefix)) continue;
    const rest = name.slice(prefix.length);
    const slash = rest.indexOf('/');
    const ok = slash > 0
      && part(rest.slice(0, slash), 96, ANY)
      && withTag(rest.slice(slash + 1), (repo) => part(repo, 96, ANY));
    return ok ? { ok: true, name: `hf.co/${rest}`, source: 'huggingface' } : { ok: false, reason: REFUSED };
  }
  const library = (n) => part(n, 80, LOWER);
  const slash = name.indexOf('/');
  const ok = slash >= 0
    ? part(name.slice(0, slash), 40, LOWER) && withTag(name.slice(slash + 1), library)
    : withTag(name, library);
  return ok ? { ok: true, name, source: 'ollama' } : { ok: false, reason: REFUSED };
}

/** A quantisation in a GGUF file name (`Llama-3.2-3B-Instruct-Q4_K_M.gguf` → `Q4_K_M`). */
export function quantFromFile(file) {
  const m = /[-._]((?:I?Q\d(?:_[A-Z0-9]+)*)|BF16|F16|F32)\.gguf$/i.exec(file ?? '');
  return m ? m[1].toUpperCase() : null;
}

/**
 * What was pasted → { ok: true, name, source, note? } or { ok: false, reason }. `note` says
 * when something was read from a link (the quantisation, or that Ollama picks one).
 */
export function pullNameFrom(input) {
  let text = typeof input === 'string' ? input.trim() : '';
  if (!text) return { ok: false, reason: 'Paste an Ollama name or a Hugging Face link first.' };
  // `ollama pull x` or `ollama run x` copied from a model page: keep only the name.
  const cmd = /^ollama\s+(?:pull|run)\s+(\S+)$/i.exec(text);
  if (cmd) text = cmd[1];
  const url = /^https?:\/\/(?:www\.)?(huggingface\.co|hf\.co|ollama\.com)\/([^?#]*)(?:[?#].*)?$/i.exec(text);
  if (!url) {
    if (/^[a-z][a-z0-9+.-]*:\/\//i.test(text)) return { ok: false, reason: 'Only links to huggingface.co or ollama.com models can be used.' };
    return checkPullName(text);
  }
  const host = url[1].toLowerCase();
  const parts = url[2].split('/').filter(Boolean);
  if (host === 'ollama.com') {
    // /library/<name>[:tag] or /<user>/<name>[:tag]
    if (parts.length !== 2) return { ok: false, reason: REFUSED };
    const name = parts[0] === 'library' ? parts[1] : `${parts[0]}/${parts[1]}`;
    return checkPullName(name);
  }
  if (parts.length < 2) return { ok: false, reason: REFUSED };
  const [user, repo, ...rest] = parts;
  // A link to one file (…/blob/main/x-Q4_K_M.gguf or …/resolve/main/…): use its quantisation.
  const file = rest.length >= 3 && ['blob', 'resolve'].includes(rest[0]) ? rest.at(-1) : null;
  const quant = file ? quantFromFile(file) : null;
  if (file && !quant) return { ok: false, reason: 'That file’s quantisation could not be read from its name. Paste the model’s page instead.' };
  const checked = checkPullName(`hf.co/${user}/${repo}${quant ? `:${quant}` : ''}`);
  if (!checked.ok) return checked;
  return {
    ...checked,
    note: quant
      ? `Quantisation ${quant}, read from the file name.`
      : 'No quantisation given, so Ollama picks one (usually Q4_K_M). Add :Q5_K_M or similar to choose.',
  };
}
