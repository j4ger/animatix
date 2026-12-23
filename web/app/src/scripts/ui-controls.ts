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

  button.addEventListener('click', async () => {
    const text = getText();
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      button.textContent = options?.copiedLabel ?? button.dataset.copiedLabel ?? 'Copied';
      button.setAttribute('data-copied', '');
      options?.onCopied?.();
      if (resetTimer !== undefined) window.clearTimeout(resetTimer);
      resetTimer = window.setTimeout(() => {
        button.textContent = defaultLabel;
        button.removeAttribute('data-copied');
        resetTimer = undefined;
      }, resetMs);
    } catch {
      // Clipboard permission declined; leave label unchanged.
    }
  });
}
