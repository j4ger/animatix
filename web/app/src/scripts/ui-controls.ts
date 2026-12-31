/** Bind WAI-ARIA roving tabindex and keyboard navigation to a `[role="tablist"]`. */
export function bindTablist(
  tablist: HTMLElement,
  onSelect: (tab: HTMLElement, index: number) => void,
): void {
  const tabs = [...tablist.querySelectorAll<HTMLElement>('[role="tab"]')];
  if (tabs.length === 0) return;

  function activate(index: number, focus: boolean) {
    const wrapped = (index + tabs.length) % tabs.length;
    tabs.forEach((tab, i) => {
      const selected = i === wrapped;
      tab.setAttribute('aria-selected', String(selected));
      tab.tabIndex = selected ? 0 : -1;
    });
    const next = tabs[wrapped];
    if (focus) next.focus();
    onSelect(next, wrapped);
  }

  tabs.forEach((tab, index) => {
    tab.addEventListener('click', () => activate(index, false));
    tab.addEventListener('keydown', event => {
      const keys: Record<string, number> = {
        ArrowLeft: index - 1,
        ArrowRight: index + 1,
        Home: 0,
        End: tabs.length - 1,
      };
      if (!Object.hasOwn(keys, event.key)) return;
      event.preventDefault();
      activate(keys[event.key], true);
    });
  });
}

export interface CopyButtonOptions {
  copiedLabel?: string;
  resetMs?: number;
  onCopied?: () => void;
}

/** Bind clipboard copy feedback with safe timer cleanup on repeated clicks. */
export function bindCopyButton(
  button: HTMLButtonElement,
  getText: () => string,
  options?: CopyButtonOptions,
): void {
  const defaultLabel = button.textContent?.trim() ?? 'Copy';
  const resetMs = options?.resetMs ?? 1500;
  let resetTimer: number | undefined;

  const announce = (message: string) => {
    let live = document.getElementById('amx-copy-live-region');
    if (!live) {
      live = document.createElement('span');
      live.id = 'amx-copy-live-region';
      live.className = 'sr-only';
      live.setAttribute('aria-live', 'polite');
      document.body.append(live);
    }
    live.textContent = '';
    requestAnimationFrame(() => {
      if (live) live.textContent = message;
    });
  };

  button.addEventListener('click', async () => {
    const text = getText();
    if (!text) return;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        throw new Error('Clipboard API unavailable');
      }
    } catch {
      try {
        const area = document.createElement('textarea');
        area.value = text;
        area.setAttribute('readonly', '');
        area.style.position = 'fixed';
        area.style.opacity = '0';
        area.style.pointerEvents = 'none';
        document.body.append(area);
        area.select();
        const ok = document.execCommand('copy');
        area.remove();
        if (!ok) throw new Error('execCommand copy failed');
      } catch {
        const errorText = button.dataset.copyErrorLabel ?? (document.documentElement.lang.startsWith('zh') ? '复制失败' : 'Copy failed');
        button.textContent = errorText;
        button.setAttribute('data-copy-error', '');
        button.removeAttribute('data-copied');
        announce(errorText);
        if (resetTimer !== undefined) window.clearTimeout(resetTimer);
        resetTimer = window.setTimeout(() => {
          button.textContent = defaultLabel;
          button.removeAttribute('data-copied');
          button.removeAttribute('data-copy-error');
          resetTimer = undefined;
        }, resetMs);
        return;
      }
    }
    {
      const copiedText = options?.copiedLabel ?? button.dataset.copiedLabel ?? 'Copied';
      button.textContent = copiedText;
      button.setAttribute('data-copied', '');
      button.removeAttribute('data-copy-error');
      announce(copiedText);
      options?.onCopied?.();
    }

    if (resetTimer !== undefined) window.clearTimeout(resetTimer);
    resetTimer = window.setTimeout(() => {
      button.textContent = defaultLabel;
      button.removeAttribute('data-copied');
      button.removeAttribute('data-copy-error');
      resetTimer = undefined;
    }, resetMs);
  });
}
