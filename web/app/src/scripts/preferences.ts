import {alertDialog} from '../lib/confirm-dialog';
import {clientUi} from '../lib/client-ui';
import {beforeLanguageSwitch} from '../lib/editor-transfer';
import {languagePreference, themePreference} from '../lib/language';

const root = document.querySelector<HTMLElement>('[data-site-preferences]');
if (root) {
  const menus = [...root.querySelectorAll('details')];
  const themes = [...root.querySelectorAll<HTMLButtonElement>('[data-theme-choice]')];

  function remember(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      // Apply the choice for this page even when storage is unavailable.
    }
  }

  function close(menu: HTMLDetailsElement) {
    menu.open = false;
    menu.querySelector('summary')?.focus({preventScroll: true});
  }

  function selectTheme(value: string) {
    if (value === 'light' || value === 'dark' || value === 'auto') document.documentElement.dataset.theme = value;
    else delete document.documentElement.dataset.theme;
    for (const button of themes) button.setAttribute('aria-pressed', String(button.dataset.themeChoice === value));
  }

  selectTheme(document.documentElement.dataset.theme ?? 'dark');

  root.addEventListener('click', event => {
    const target = (event.target as Element).closest<HTMLElement>('[data-theme-choice], [data-language]');
    if (!target || !(event instanceof MouseEvent)) return;
    const menu = target.closest('details')!;
    const theme = target.dataset.themeChoice;
    if (theme) {
      selectTheme(theme);
      remember(themePreference, theme);
      close(menu);
      return;
    }
    if (!(target instanceof HTMLAnchorElement) || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    const language = target.dataset.language!;
    const next = new URL(target.href);
    next.search = location.search;
    next.hash = location.hash;
    if (next.href !== location.href && !beforeLanguageSwitch()) {
      const t = clientUi();
      void alertDialog({
        title: t('web-dialog-alert-title'),
        message: root.dataset.transferError ?? '',
        confirmLabel: t('web-dialog-ok'),
      });
      return;
    }
    remember(languagePreference, language);
    close(menu);
    if (next.href !== location.href) location.assign(next.href);
  });

  for (const menu of menus) {
    menu.addEventListener('toggle', () => {
      if (menu.open) for (const other of menus) if (other !== menu) other.open = false;
    });
    menu.addEventListener('keydown', event => {
      if (event.key === 'Escape' && menu.open) close(menu);
    });
    menu.addEventListener('focusout', event => {
      if (menu.open && !menu.contains(event.relatedTarget as Node | null)) {
        menu.open = false;
      }
    });
  }
  document.addEventListener('click', event => {
    if (!root.contains(event.target as Node)) for (const menu of menus) menu.open = false;
  });
}
