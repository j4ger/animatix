import {desktopPlatform} from '../lib/desktop-platform';
import {bindCopyButton, bindTablist} from './ui-controls';

export function initInstallPanel(
  doc: ParentNode = document,
  nav: Parameters<typeof desktopPlatform>[0] = navigator,
): void {
  const install = doc.querySelector<HTMLElement>('[data-install]');
  if (!install) return;

  const tabs = [...install.querySelectorAll<HTMLButtonElement>('[role=tab]')];
  const panels = [...install.querySelectorAll<HTMLElement>('[role=tabpanel]')];
  const osButtons = [...install.querySelectorAll<HTMLButtonElement>('[data-os-switch]')];
  const osPanels = [...install.querySelectorAll<HTMLElement>('[data-platform-panel]')];
  const copyBtn = install.querySelector<HTMLButtonElement>('[data-copy-active]');
  const webCopyBtn = install.querySelector<HTMLButtonElement>('[data-copy-web]');
  const webCode = install.querySelector<HTMLElement>('[data-web-code]');
  const detected = desktopPlatform(nav);
  const initialOs = detected === 'windows' ? 'windows' : 'unix';

  function selectTab(tab: HTMLButtonElement) {
    for (const item of tabs) {
      item.tabIndex = item === tab ? 0 : -1;
      item.setAttribute('aria-selected', String(item === tab));
    }
    for (const panel of panels) panel.hidden = panel.id !== tab.getAttribute('aria-controls');
  }

  function selectOs(osId: string) {
    for (const btn of osButtons) {
      const active = btn.dataset.osSwitch === osId;
      btn.classList.toggle('is-active', active);
      btn.setAttribute('aria-pressed', String(active));
    }
    for (const panel of osPanels) {
      panel.hidden = panel.dataset.platformPanel !== osId;
    }
  }

  selectOs(initialOs);
  if (tabs[0]) selectTab(tabs[0]);

  osButtons.forEach(btn => {
    btn.addEventListener('click', () => {
      const target = btn.dataset.osSwitch;
      if (target) selectOs(target);
    });
  });

  const tablist = install.querySelector<HTMLElement>('[role="tablist"]') ?? tabs[0]?.parentElement;
  if (tablist) {
    bindTablist(tablist, tab => selectTab(tab as HTMLButtonElement));
  }

  if (copyBtn) {
    bindCopyButton(
      copyBtn,
      () => {
        const activePanel = panels.find(panel => !panel.hidden);
        const visibleCode = activePanel?.querySelector<HTMLElement>('pre:not([hidden]) code');
        return visibleCode?.textContent ?? '';
      },
      {resetMs: 1600},
    );
  }

  if (webCopyBtn && webCode) {
    bindCopyButton(webCopyBtn, () => webCode.textContent ?? '', {resetMs: 1600});
  }

}

if (typeof document !== 'undefined' && typeof navigator !== 'undefined') {
  initInstallPanel();
}
