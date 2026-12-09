// S8a: the curated first models the setup offers. Data only, shipped with the app (Observatory
// never looks anything up online). Refresh it each release (docs/HANDOFF.md, "S8a": check
// every tag, size and licence on its ollama.com/library page; Ollama shows the download size).
//
// Why these: well-known general-purpose models from Ollama's own library with permissive or
// widely used licences, in steps of size so each PC gets one that fits on its graphics card.
// Qwen3 (Apache 2.0) is the backbone because it is strong for its size at every step and has
// the plainest licence; Llama 3.2 and Gemma 3 add a second choice where they are good at the
// same size. Sizes are Ollama's download sizes for the default (4-bit) tags.
//
// Fields: tag (the Ollama name), name, sizeBytes (download), tier ('light' | 'balanced' |
// 'best'), cpu (sensible without a graphics card), minVramGb / minRamGb (rough guides shown to
// the owner; the fit check from chat/fit.js decides), goodFor, about, licence.

const GB = 1e9;

export const CATALOG_CHECKED = '2026-12-09';

export const CATALOG = Object.freeze([
  {
    tag: 'gemma3:1b', name: 'Gemma 3 1B', sizeBytes: 0.815 * GB, tier: 'light', cpu: true,
    minVramGb: 2, minRamGb: 4,
    goodFor: 'Quick questions on almost any PC',
    about: 'A very small model from Google. Fast even without a graphics card; simple answers only.',
    licence: 'Gemma Terms of Use (free to use; Google’s use policy applies).',
  },
  {
    tag: 'llama3.2:3b', name: 'Llama 3.2 3B', sizeBytes: 2.0 * GB, tier: 'light', cpu: true,
    minVramGb: 4, minRamGb: 8,
    goodFor: 'Everyday questions, summaries, short writing',
    about: 'A small, quick model from Meta. Good for everyday chat; weaker at hard reasoning.',
    licence: 'Llama 3.2 Community License (free for most uses; Meta’s use policy applies).',
  },
  {
    tag: 'qwen3:4b', name: 'Qwen3 4B', sizeBytes: 2.5 * GB, tier: 'light', cpu: true,
    minVramGb: 4, minRamGb: 8,
    goodFor: 'Everyday questions, with optional thinking',
    about: 'A small model from Alibaba that can think step by step before answering.',
    licence: 'Apache 2.0 (free for any use).',
  },
  {
    tag: 'qwen3:8b', name: 'Qwen3 8B', sizeBytes: 5.2 * GB, tier: 'balanced', cpu: false,
    minVramGb: 8, minRamGb: 16,
    goodFor: 'Most things: writing, explaining, coding help',
    about: 'A strong all-rounder that fits most gaming graphics cards. Can think step by step.',
    licence: 'Apache 2.0 (free for any use).',
  },
  {
    tag: 'gemma3:12b', name: 'Gemma 3 12B', sizeBytes: 8.1 * GB, tier: 'balanced', cpu: false,
    minVramGb: 10, minRamGb: 16,
    goodFor: 'Writing and explaining, many languages',
    about: 'A capable mid-size model from Google with good writing in many languages.',
    licence: 'Gemma Terms of Use (free to use; Google’s use policy applies).',
  },
  {
    tag: 'qwen3:14b', name: 'Qwen3 14B', sizeBytes: 9.3 * GB, tier: 'best', cpu: false,
    minVramGb: 12, minRamGb: 16,
    goodFor: 'Harder questions, longer answers, coding',
    about: 'Noticeably stronger than the 8B at reasoning and code; needs a 12 GB card or more.',
    licence: 'Apache 2.0 (free for any use).',
  },
  {
    tag: 'gemma3:27b', name: 'Gemma 3 27B', sizeBytes: 17 * GB, tier: 'best', cpu: false,
    minVramGb: 20, minRamGb: 32,
    goodFor: 'High-quality writing and explanation',
    about: 'Google’s largest Gemma 3. Needs a large graphics card (20 GB or more).',
    licence: 'Gemma Terms of Use (free to use; Google’s use policy applies).',
  },
  {
    tag: 'qwen3:32b', name: 'Qwen3 32B', sizeBytes: 20 * GB, tier: 'best', cpu: false,
    minVramGb: 24, minRamGb: 32,
    goodFor: 'The hardest questions this setup offers',
    about: 'The largest model here. Needs a 24 GB graphics card.',
    licence: 'Apache 2.0 (free for any use).',
  },
]);
