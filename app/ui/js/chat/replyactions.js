// What can be clicked inside replies (pages/chat.js is the coordinator), delegated because
// replies are built once: code-block Copy and Preview, and links. Links never navigate the app
// window: the core checks the address and opens it in the default browser. Right-click (or the
// context-menu key) offers Open and Copy link.

import { errorText, linkForBrowser, outboundLinkDialog } from './chatfmt.js';
import { chatIcon } from './view.js';
import { confirmDialog, toast } from './dialog.js';
import { openPreview } from './preview.js';
import { startMathCopy } from './richtext.js';

export function startReplyActions(ctx) {
  const { scrollEl } = ctx.dom;
  const { api } = ctx;

  /** Shows a code block as an HTML preview (chat/preview.js). */
  const preview = (code) => openPreview(code, api.previewCreate);

  async function copyText(text, button) {
    try {
      await navigator.clipboard.writeText(text);
      if (!button) return;
      button.classList.add('copied');
      if (button.classList.contains('md-copy')) {
        button.textContent = 'Copied';
        setTimeout(() => { button.textContent = 'Copy'; button.classList.remove('copied'); }, 1400);
      } else {
        const old = button.firstElementChild;
        button.replaceChildren(chatIcon('check'));
        setTimeout(() => { button.replaceChildren(old); button.classList.remove('copied'); }, 1400);
      }
    } catch {
      toast('Could not copy. Select the text and press Ctrl+C instead.', { kind: 'error' });
    }
  }

  /**
   * Whether the conversation behind `link` read files from the computer (rows marked by
   * chat/view.js): this message or any before it in the main chat. A side-chat link counts the
   * main chat, which the side chat may have been shown.
   */
  function readFiles(link) {
    const row = link.closest('.msg');
    if (!row || !scrollEl.contains(row)) return Boolean(scrollEl.querySelector('.msg[data-read-files]'));
    for (let r = row; r; r = r.previousElementSibling) if (r.dataset?.readFiles) return true;
    return false;
  }

  async function linkAction(link) {
    const href = link.dataset.href;
    if (!href) return;
    // Security review 2026-12-09: words that read as another address ask first. Review 03 F15:
    // so does any link after the conversation read files, naming the host it would go to.
    const question = outboundLinkDialog(link.textContent, href, {
      deceptive: Boolean(link.dataset.deceptive),
      readFiles: readFiles(link),
    });
    if (question && !(await confirmDialog(question))) return;
    api.openExternal(linkForBrowser(href))
      .catch((err) => toast(`Could not open the link. ${errorText(err)}`, { kind: 'error', timeout: 6000 }));
  }

  // One small menu for every link, built once.
  const linkMenu = document.createElement('div');
  linkMenu.className = 'ctx-menu';
  linkMenu.setAttribute('role', 'menu');
  linkMenu.hidden = true;
  let menuLink = null;
  const menuItem = (label, icon, run) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.setAttribute('role', 'menuitem');
    b.append(chatIcon(icon), document.createTextNode(label));
    b.addEventListener('click', () => {
      const link = menuLink;
      closeLinkMenu();
      if (link) run(link);
    });
    return b;
  };
  const menuHost = document.createElement('div');
  menuHost.className = 'ctx-menu-host';
  linkMenu.append(
    menuHost,
    menuItem('Open in browser', 'external', linkAction),
    menuItem('Copy link', 'copy', (link) => {
      navigator.clipboard.writeText(link.dataset.href).then(
        () => toast('Link copied.'),
        () => toast('Could not copy the link.', { kind: 'error' }),
      );
    }),
  );
  document.body.append(linkMenu);

  function openLinkMenu(link, x, y) {
    menuLink = link;
    let host = link.dataset.href;
    try { host = new URL(host).host; } catch { /* shown as is */ }
    menuHost.textContent = host;
    linkMenu.hidden = false;
    // Kept inside the window; positioned through the CSSOM (allowed by the CSP).
    const r = linkMenu.getBoundingClientRect();
    linkMenu.style.left = `${Math.max(8, Math.min(x, innerWidth - r.width - 8))}px`;
    linkMenu.style.top = `${Math.max(8, Math.min(y, innerHeight - r.height - 8))}px`;
    linkMenu.querySelector('[role="menuitem"]').focus();
  }

  function closeLinkMenu() {
    if (linkMenu.hidden) return;
    const refocus = linkMenu.contains(document.activeElement);
    linkMenu.hidden = true;
    const link = menuLink;
    menuLink = null;
    if (refocus && link?.isConnected) link.focus();
  }
  document.addEventListener('pointerdown', (e) => { if (!linkMenu.contains(e.target)) closeLinkMenu(); });
  document.addEventListener('keydown', (e) => {
    if (linkMenu.hidden) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      closeLinkMenu();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const items = [...linkMenu.querySelectorAll('[role="menuitem"]')];
      const i = items.indexOf(document.activeElement);
      items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length].focus();
    }
  });
  window.addEventListener('blur', closeLinkMenu);
  scrollEl.addEventListener('scroll', closeLinkMenu, { passive: true });
  scrollEl.addEventListener('contextmenu', (e) => {
    const link = e.target.closest('a.md-link');
    if (!link) return;
    e.preventDefault();
    if (e.clientX === 0 && e.clientY === 0) {
      // From the keyboard (context-menu key): open below the link.
      const r = link.getBoundingClientRect();
      openLinkMenu(link, r.left, r.bottom + 4);
    } else {
      openLinkMenu(link, e.clientX, e.clientY);
    }
  });

  scrollEl.addEventListener('click', (e) => {
    const link = e.target.closest('a.md-link');
    if (link) {
      e.preventDefault();
      linkAction(link);
      return;
    }
    const code = () => e.target.closest('.md-code')?.querySelector('pre')?.textContent ?? '';
    const copy = e.target.closest('[data-copy="code"]');
    if (copy) copyText(code(), copy);
    else if (e.target.closest('[data-preview="code"]')) preview(code());
  });
  scrollEl.addEventListener('keydown', (e) => {
    const link = e.target.closest?.('a.md-link');
    if (link && e.key === 'Enter') {
      e.preventDefault();
      linkAction(link);
    }
  });

  // S11: a selection with drawn maths in it copies the maths' LaTeX source.
  startMathCopy(document);

  return {
    copyText, linkAction, preview,
    linkMenuOpen: () => !linkMenu.hidden,
  };
}
