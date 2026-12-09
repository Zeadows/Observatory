// S8a: the curated first models the setup offers. Data only, shipped with the app (Observatory
// never looks anything up online). Refresh it each release (docs/HANDOFF.md, "S8a model list":
// open each tag's ollama.com/library page, copy the default download size and context, and
// update CATALOG_CHECKED).
//
// Why these: current general-purpose models from Ollama's own library, in steps of size so
// every PC gets three that fit: Qwen 3.5 (0.8B to 9B) and Qwen 3.6 27B, Gemma 4 (E2B to 31B),
// gpt-oss 20B, and Llama 3.2 3B as a small, dependable fallback. Sizes are Ollama's download
// sizes for the default tag (its default quantisation), so the page says "about". Never a
// cloud or MLX tag: those don't run on this PC (cloud) or on Windows (MLX).
//
// Licences: only stated where the model's ollama.com page states it (gpt-oss: Apache 2.0).
// The others say "see the model page" and link it; a licence is never guessed.
//
// Fields: tag (the Ollama name), name, sizeBytes (download), context (in words), features,
// tier (the kind of choice it is: 'light' fast and small, 'balanced' a strong all-rounder,
// 'best' as good as fits), cpu (its place among the three offered without a graphics card:
// 'light', 'balanced' or 'alt'; false when it is too slow without one), minRamGb (the computer's
// memory it wants), goodFor, about (one short line), licence (only when its page states one).
// The fit check from chat/fit.js decides what fits the graphics card.

const GB = 1e9;

export const CATALOG_CHECKED = '2026-12-09';

export const CATALOG = Object.freeze([
  {
    tag: 'qwen3.5:0.8b', name: 'Qwen 3.5 0.8B', sizeBytes: 1.2 * GB, context: '256K', tier: 'light', cpu: 'light', minRamGb: 4,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'Quick questions on almost any PC',
    about: 'Tiny and fast, even without a graphics card. Simple answers only.',
  },
  {
    tag: 'llama3.2:3b', name: 'Llama 3.2 3B', sizeBytes: 2.0 * GB, context: '128K', tier: 'light', cpu: 'alt', minRamGb: 8,
    features: ['tools'],
    goodFor: 'Everyday chat, summaries, short writing',
    about: 'A small, dependable model from Meta. Weaker at hard reasoning.',
  },
  {
    tag: 'qwen3.5:2b', name: 'Qwen 3.5 2B', sizeBytes: 2.7 * GB, context: '256K', tier: 'light', cpu: 'balanced', minRamGb: 8,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'Everyday questions, with optional thinking',
    about: 'Small and quick; can look at pictures and think step by step.',
  },
  {
    tag: 'qwen3.5:4b', name: 'Qwen 3.5 4B', sizeBytes: 3.3 * GB, context: '256K', tier: 'light', cpu: false, minRamGb: 8,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'Everyday questions and light coding help',
    about: 'A capable small model; usable without a graphics card on a fast PC.',
  },
  {
    tag: 'gemma4:e2b', name: 'Gemma 4 E2B', sizeBytes: 4.6 * GB, context: '128K', tier: 'light', cpu: false, minRamGb: 8,
    features: ['vision', 'audio', 'tools', 'thinking'],
    goodFor: 'Quick answers, pictures and sound',
    about: 'Google’s smallest Gemma 4; also understands pictures and sound.',
  },
  {
    tag: 'qwen3.5:9b', name: 'Qwen 3.5 9B', sizeBytes: 6.6 * GB, context: '256K', tier: 'balanced', cpu: false, minRamGb: 16,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'Most things: writing, explaining, coding help',
    about: 'A strong all-rounder that fits most gaming graphics cards.',
  },
  {
    tag: 'gemma4:e4b', name: 'Gemma 4 E4B', sizeBytes: 6.6 * GB, context: '128K', tier: 'light', cpu: false, minRamGb: 16,
    features: ['vision', 'audio', 'tools', 'thinking'],
    goodFor: 'Fast everyday chat, pictures and sound',
    about: 'A small, quick Gemma 4; also understands pictures and sound.',
  },
  {
    tag: 'gemma4:12b', name: 'Gemma 4 12B', sizeBytes: 7.7 * GB, context: '256K', tier: 'balanced', cpu: false, minRamGb: 16,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'Writing and explaining, many languages',
    about: 'A capable mid-size model from Google; good writing in many languages.',
  },
  {
    tag: 'gpt-oss:20b', name: 'gpt-oss 20B', sizeBytes: 14 * GB, context: '128K', tier: 'best', cpu: false, minRamGb: 16,
    features: ['tools', 'thinking'],
    goodFor: 'Reasoning, coding and longer answers (no pictures)',
    about: 'OpenAI’s open-weight model, built for step-by-step reasoning.',
    licence: 'Apache 2.0 (as its ollama.com page states).',
  },
  {
    tag: 'gemma4:26b', name: 'Gemma 4 26B', sizeBytes: 16 * GB, context: '256K', tier: 'best', cpu: false, minRamGb: 32,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'High-quality writing and explanation',
    about: 'A large Gemma 4 for cards with 20 GB or more.',
  },
  {
    tag: 'qwen3.6:27b', name: 'Qwen 3.6 27B', sizeBytes: 18 * GB, context: '256K', tier: 'best', cpu: false, minRamGb: 32,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'Hard questions, long answers, coding',
    about: 'A large Qwen for 24 GB graphics cards.',
  },
  {
    tag: 'gemma4:31b', name: 'Gemma 4 31B', sizeBytes: 19 * GB, context: '256K', tier: 'best', cpu: false, minRamGb: 32,
    features: ['vision', 'tools', 'thinking'],
    goodFor: 'The hardest questions this setup offers',
    about: 'The largest model here; needs a 24 GB graphics card.',
  },
]);
