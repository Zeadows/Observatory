// S8a: every outside web address the setup and the Local AI control show, in one place.
// Observatory never fetches any of them: each opens in the owner's browser through the core's
// checked `open_external` command, and only when the owner clicks it. A test checks that no
// other setup or Local AI file contains a web address.

export const LINKS = Object.freeze({
  /** Ollama's own download page (the installer comes from there, run by the owner). */
  ollamaDownload: 'https://ollama.com/download',
  /** S9: Ollama's Linux download page (its install command and the manual way). */
  ollamaDownloadLinux: 'https://ollama.com/download/linux',
  /** Ollama's model library, for reading about a model before downloading it. */
  ollamaLibrary: 'https://ollama.com/library',
  /** canirun.ai: grades S to F for how well a model and quantisation run on a PC (estimates). */
  canIRun: 'https://canirun.ai/',
  /** Hugging Face, filtered to GGUF models (the format Ollama runs). */
  huggingFaceGguf: 'https://huggingface.co/models?library=gguf',
});

/**
 * S9: the command Ollama's Linux download page gives. Observatory never runs it: the setup shows
 * it with a Copy button, and the owner runs it in a terminal (it asks for their password).
 */
export const OLLAMA_LINUX_INSTALL_COMMAND = 'curl -fsSL https://ollama.com/install.sh | sh';

/** The library page of one Ollama model (`qwen3:8b` → …/library/qwen3), or null. */
export function libraryPage(tag) {
  const name = typeof tag === 'string' ? tag.split(':')[0] : '';
  return /^[a-z0-9][a-z0-9._-]{0,79}$/.test(name) ? `${LINKS.ollamaLibrary}/${name}` : null;
}
