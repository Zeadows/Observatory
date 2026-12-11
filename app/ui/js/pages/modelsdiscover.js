import { el, setText } from '../dom.js';
import { bytesText } from '../format.js';
import { errorText } from '../chat/chatfmt.js';
import { FITTING, libraryFit, quantNote, variantNotes } from './modelslibraryfmt.js';
import { OLLAMA_CONTEXT } from '../chat/fit.js';

export function buildDiscover(panel, { api, downloadBlock, testedRate, download }) {
  const intro = el('p', 'models-muted', 'Searching sends your search words and IP address to ollama.com and huggingface.co. Opening this tab does not contact either site. Search online also fetches file sizes and model card labels.');
  const form = el('form', 'models-search');
  const input = el('input', 'settings-search-input');
  input.type = 'search';
  input.maxLength = 100;
  input.required = true;
  input.placeholder = 'Search by model name';
  input.setAttribute('aria-label', 'Model name or search phrase');
  const submit = el('button', 'btn btn-primary', 'Search online');
  submit.type = 'submit';
  form.append(input, submit);
  const filter = el('input');
  filter.type = 'checkbox';
  const filterLabel = el('label', 'models-filter');
  filterLabel.append(filter, document.createTextNode('Only show choices that fit this PC'));
  const estimate = el('p', 'models-muted');
  const note = el('p', 'models-status', 'Enter a model name to search both catalogs.');
  note.setAttribute('role', 'status');
  const downloadsNote = el('p', 'models-muted models-status');
  const results = el('div', 'models-results');
  panel.append(intro, form, filterLabel, estimate, note, downloadsNote, results);
  let response = null;
  let memory = {};

  function choiceFacts(choice) {
    const size = bytesText(choice.sizeBytes, 'Size unknown');
    const fit = libraryFit(choice.sizeBytes, memory.gpu, memory.ram);
    const rate = testedRate(choice.pullName);
    const speed = rate ? `${rate.toFixed(1)} tokens/s in your local test` : fit.speed;
    return { text: `${size} · ${fit.label} · ${speed}`, tooltip: fit.check?.tooltip ?? '' };
  }

  function factsLine(choice, prefix = '') {
    const facts = choiceFacts(choice);
    const line = el('p', 'models-muted', prefix + facts.text);
    if (facts.tooltip) line.title = facts.tooltip;
    return line;
  }

  function choiceRow(model, choice, source, alternative) {
    const row = el('li', 'models-choice');
    row.append(
      el('strong', '', choice.label),
      factsLine(choice),
      el('p', 'models-muted', choice.quant ? `${choice.quant} · ${quantNote(choice.quant)}` : quantNote(null)),
    );
    if (choice.sharded) {
      const text = alternative
        ? `Ollama can’t pull these split files. Try the single-file choice ${alternative.label}.`
        : 'Ollama can’t pull these split files. Look for a single-file GGUF.';
      row.append(el('p', 'models-muted', text));
    } else if (choice.pullName) {
      const btn = el('button', 'btn btn-small', 'Download');
      btn.type = 'button';
      btn.disabled = Boolean(downloadBlock());
      btn.setAttribute('aria-label', `Download ${model.name} ${choice.label}`);
      btn.addEventListener('click', () => download(choice, source));
      row.append(btn);
    } else {
      row.append(el('p', 'models-muted', 'Direct download unavailable for this choice.'));
    }
    return row;
  }

  function renderModel(model, choices, source) {
    const card = el('article', 'models-card');
    card.append(el('h4', '', model.name));
    const labels = [model.licence ? `Licence · ${model.licence}` : 'Licence unpublished'];
    if (model.warnings.length) labels.push(...model.warnings.map((warning) => `Content or access label · ${warning}`));
    card.append(el('p', 'models-muted', labels.join(' · ')));
    for (const text of variantNotes(model.name)) card.append(el('p', 'models-muted', text));
    if (model.error) card.append(el('p', 'models-error', model.error));
    else if (!choices.length) card.append(el('p', 'models-muted', 'No GGUF choices were found.'));
    else {
      const featured = choices.find((choice) => choice.label === 'latest')
        ?? choices.find((choice) => choice.quant === 'Q4_K_M' && !choice.sharded)
        ?? choices[0];
      card.append(factsLine(featured, `${featured.quant ?? featured.label} · `));
      const list = el('ul', 'models-choices');
      const alternative = model.choices.find((choice) => choice.pullName && !choice.sharded);
      list.append(...choices.map((choice) => choiceRow(model, choice, source, alternative)));
      const details = el('details', 'models-variants');
      details.dataset.model = model.name;
      details.dataset.source = source;
      details.append(el('summary', '', `${choices.length} ${choices.length === 1 ? 'choice' : 'choices'}`), list);
      if (model.moreChoices) details.append(el('p', 'models-muted', 'The catalog has additional choices.'));
      card.append(details);
    }
    return card;
  }

  function render() {
    if (!response) return;
    const opened = Array.from(results.querySelectorAll('details[open]'), (details) => `${details.dataset.source}/${details.dataset.model}`);
    results.replaceChildren();
    for (const [source, key] of [['Ollama library', 'ollama'], ['Hugging Face GGUF', 'hugging_face']]) {
      const section = el('section', 'models-source');
      section.append(el('h3', '', source));
      const reply = response[key];
      if (!reply || reply.error) section.append(el('p', 'models-error', reply?.error ?? 'This catalog did not answer.'));
      else {
        const models = reply.models.map((model) => ({
          model,
          choices: model.choices.filter((choice) => !filter.checked
            || FITTING.has(libraryFit(choice.sizeBytes, memory.gpu, memory.ram).id)),
        })).filter(({ choices }) => !filter.checked || choices.length);
        if (!models.length) section.append(el('p', 'models-muted', filter.checked ? 'No matching choices with a known fit.' : 'No models matched this search.'));
        else section.append(...models.map(({ model, choices }) => renderModel(model, choices, source)));
      }
      results.append(section);
    }
    for (const details of results.querySelectorAll('details')) {
      details.open = opened.includes(`${details.dataset.source}/${details.dataset.model}`);
    }
  }

  filter.addEventListener('change', render);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const query = input.value.trim();
    if (!query || submit.disabled) return;
    submit.disabled = true;
    response = null;
    results.replaceChildren();
    setText(note, 'Searching ollama.com and huggingface.co…');
    try {
      const [search, sample] = await Promise.all([
        api.discoverModels(query),
        api.telemetry().catch(() => null),
      ]);
      memory = { gpu: sample?.gpu?.state === 'running' ? sample.gpu : null, ram: sample?.memory_total_bytes };
      setText(estimate, `Fit is an estimate made the same way as in setup: the file size, plus memory for a ${OLLAMA_CONTEXT.toLocaleString('en-GB')}-token context and some working room, against the whole graphics card (${bytesText(memory.gpu?.memory_total_bytes, 'GPU memory unknown')}) and then system memory (${bytesText(memory.ram, 'RAM unknown')}). Other loaded models, longer chats and other apps need more. Point at a fit for the sums.`);
      response = search;
      setText(note, 'Search complete. Choose a model to compare its files.');
      render();
    } catch (error) {
      setText(note, errorText(error));
    } finally {
      submit.disabled = false;
    }
  });
  return {
    focus: () => input.focus(),
    render,
    sync() {
      const reason = downloadBlock();
      setText(downloadsNote, reason);
      for (const button of results.querySelectorAll('button')) button.disabled = Boolean(reason);
    },
  };
}
