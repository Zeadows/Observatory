// S8a: the chat self-test's setup step. Through the real UI: the Local AI control in the top
// bar, the setup's system check (the fake Ollama answers, so it shows as running, started
// outside Observatory), and a download from "Find your own model": the name is pasted, the
// Download button pressed, the progress shown to the end (in the setup and in the top bar's
// download line, which has Cancel). The core checks the fake got exactly
// one `/api/pull` of that name (diag/selftest.rs `verify_setup`). Nothing is started: the
// self-test's Local AI can't start programs.

/** The name the core expects (diag/selftest.rs SETUP_PULL). */
const PULL = 'selftest/tiny:1b';

export async function runSetupSelftest({ waitFor }) {
  const out = { rows: {}, localAi: null, progressSeen: false, indicatorSeen: false, pulled: false };
  try {
    // S12a: the top bar's status chip (it replaced the Local AI button).
    const control = await waitFor('the status chip', () => {
      const b = document.querySelector('#status-chip');
      return b && !b.hidden && b.dataset.state === 'running' && b;
    });
    out.localAi = control.querySelector('.status-chip-state').textContent;

    window.dispatchEvent(new CustomEvent('observatory:open-setup', { detail: { step: 'system' } }));
    await waitFor('the system check', () => document.querySelector('.setup-dialog[open][data-step="system"] .setup-rows dd[data-row="running"]'));
    for (const dd of document.querySelectorAll('.setup-dialog .setup-rows dd[data-row]')) out.rows[dd.dataset.row] = dd.querySelector('.setup-row-text')?.textContent ?? '';

    window.dispatchEvent(new CustomEvent('observatory:open-setup', { detail: { step: 'find' } }));
    const input = await waitFor('the paste box', () => document.querySelector('.setup-dialog[open][data-step="find"] .setup-input'));
    input.value = PULL;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    const button = await waitFor('the Download button', () => document.querySelector('.setup-dialog .setup-ref-pull .setup-pull .btn-primary'));
    button.click();
    const text = document.querySelector('.setup-dialog .setup-ref-pull .setup-pull-text');
    await waitFor('the download to finish', () => {
      if (/Downloading… /.test(text.textContent)) out.progressSeen = true;
      const bar = document.querySelector('#pull-indicator');
      if (bar && !bar.hidden && bar.querySelector('button')?.textContent === 'Cancel') out.indicatorSeen = true;
      return text.textContent === `${PULL} is ready.`;
    });
    out.pulled = true;
  } catch (err) {
    out.error = String(err?.message ?? err);
  }
  document.querySelector('.setup-dialog[open]')?.close();
  return out;
}
