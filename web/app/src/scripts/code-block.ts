export function initCodeBlocks(doc: ParentNode = document): void {
  for (const btn of doc.querySelectorAll<HTMLButtonElement>('[data-docs-copy]')) {
  if (btn.dataset.copyBound) continue;
  btn.dataset.copyBound = '1';
  const defaultLabel = btn.textContent ?? 'Copy';
  let labelTimer: number | undefined;
  let flashTimer: number | undefined;
  let activeFlashListener: (() => void) | undefined;

  const triggerFlash = () => {
    window.clearTimeout(flashTimer);
    if (activeFlashListener) {
      btn.removeEventListener('animationend', activeFlashListener);
      activeFlashListener = undefined;
    }
    btn.classList.remove('is-copy-flash');
    void btn.offsetWidth;
    btn.classList.add('is-copy-flash');
    const clearFlash = () => {
      window.clearTimeout(flashTimer);
      btn.removeEventListener('animationend', clearFlash);
      if (activeFlashListener === clearFlash) activeFlashListener = undefined;
      btn.classList.remove('is-copy-flash');
    };
    activeFlashListener = clearFlash;
    flashTimer = window.setTimeout(clearFlash, 200);
    btn.addEventListener('animationend', clearFlash, {once: true});
  };

  const writeClipboard = async (text: string) => {
    if (navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        // Fall back to execCommand when Clipboard API is denied or unavailable.
      }
    }
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    area.style.pointerEvents = 'none';
    document.body.append(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand('copy');
    } catch {
      ok = false;
    }
    area.remove();
    return ok;
  };

  btn.addEventListener('click', async () => {
    const code = btn.closest('.docs-snippet')?.querySelector('code')?.textContent ?? '';
    if (!code) return;
    const copied = await writeClipboard(code);
    const statusEl = btn.closest('.docs-snippet')?.querySelector<HTMLElement>('[data-copy-status]');
    if (copied) {
      triggerFlash();
      const label = btn.dataset.copiedLabel ?? 'Copied';
      btn.textContent = label;
      btn.setAttribute('data-copied', '');
      btn.removeAttribute('data-copy-error');
      if (statusEl) statusEl.textContent = label;
    } else {
      const label = btn.dataset.copyErrorLabel ?? 'Copy failed';
      btn.textContent = label;
      btn.setAttribute('data-copy-error', '');
      btn.removeAttribute('data-copied');
      if (statusEl) statusEl.textContent = label;
    }
    window.clearTimeout(labelTimer);
    labelTimer = window.setTimeout(() => {
      btn.textContent = defaultLabel;
      btn.removeAttribute('data-copied');
      btn.removeAttribute('data-copy-error');
    }, 1600);
  });
}
}

if (typeof document !== 'undefined') {
  initCodeBlocks();
}
