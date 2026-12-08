import {desktopPlatform} from '../lib/desktop-platform';

const install = document.querySelector<HTMLElement>('[data-install]');
if (install) {
  const tabs = [...install.querySelectorAll<HTMLButtonElement>('[role=tab]')];
  const panels = [...install.querySelectorAll<HTMLElement>('[role=tabpanel]')];
  const osPanels = [...install.querySelectorAll<HTMLElement>('[data-platform-panel]')];
  const copyBtn = install.querySelector<HTMLButtonElement>('[data-copy-active]');
  const platformName = desktopPlatform(navigator) ?? 'linux';

  function selectTab(tab: HTMLButtonElement) {
    for (const item of tabs) {
      item.tabIndex = item === tab ? 0 : -1;
      item.setAttribute('aria-selected', String(item === tab));
    }
    for (const panel of panels) panel.hidden = panel.id !== tab.getAttribute('aria-controls');
  }

  for (const panel of osPanels) panel.hidden = panel.dataset.platformPanel !== platformName;
  if (tabs[0]) selectTab(tabs[0]);

  tabs.forEach((tab, index) => {
    tab.addEventListener('click', () => selectTab(tab));
    tab.addEventListener('keydown', event => {
      const keys: Record<string, number> = {ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: tabs.length - 1};
      if (!Object.hasOwn(keys, event.key)) return;
      event.preventDefault();
      const next = tabs[(keys[event.key] + tabs.length) % tabs.length];
      selectTab(next);
      next.focus();
    });
  });

  if (copyBtn) {
    const defaultLabel = copyBtn.textContent ?? 'Copy';
    copyBtn.addEventListener('click', async () => {
      const activePanel = panels.find(panel => !panel.hidden);
      const visibleCode = activePanel?.querySelector<HTMLElement>('pre:not([hidden]) code');
      const text = visibleCode?.textContent ?? '';
      if (!text) return;
      try {
        await navigator.clipboard.writeText(text);
        copyBtn.textContent = copyBtn.dataset.copiedLabel ?? 'Copied';
        copyBtn.setAttribute('data-copied', '');
        window.setTimeout(() => {
          copyBtn.textContent = defaultLabel;
          copyBtn.removeAttribute('data-copied');
        }, 1600);
      } catch {
        // Clipboard permission denied; leave label unchanged.
      }
    });
  }
}
