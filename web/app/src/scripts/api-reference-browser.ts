export function initApiReferenceBrowser(doc: ParentNode = document): void {
  const root = doc.querySelector<HTMLElement>('[data-api-browser]');
  if (!root) return;

  const tabs = [...root.querySelectorAll<HTMLButtonElement>('[data-api-tab]')];
  const panels = [...root.querySelectorAll<HTMLElement>('[data-api-panel]')];
  const searchInput = root.querySelector<HTMLInputElement>('[data-api-search]');
  const matchCountEl = root.querySelector<HTMLElement>('[data-api-match-count]');
  const emptyEl = root.querySelector<HTMLElement>('[data-api-empty]');
  const clearBtn = root.querySelector<HTMLButtonElement>('[data-api-clear]');
  const chipGroups = new Map<string, HTMLButtonElement[]>();
  for (const chipGroup of root.querySelectorAll<HTMLElement>('[data-api-chips]')) {
    const tabName = chipGroup.dataset.apiChips;
    if (!tabName) continue;
    chipGroups.set(tabName, [...chipGroup.querySelectorAll<HTMLButtonElement>('[data-api-chip]')]);
  }

  let activeTab = 'actors';
  const activeChip: Record<string, string> = {
    actors: 'all',
    properties: 'all',
    callables: 'all',
    effects: 'all',
  };

  const syncUrl = () => {
    const url = new URL(location.href);
    if (activeTab === 'actors') url.searchParams.delete('tab');
    else url.searchParams.set('tab', activeTab);
    const chip = activeChip[activeTab] ?? 'all';
    if (chip === 'all') url.searchParams.delete('cat');
    else url.searchParams.set('cat', chip);
    const query = (searchInput?.value ?? '').trim();
    if (!query) url.searchParams.delete('q');
    else url.searchParams.set('q', query);
    const next = `${url.pathname}${url.search}${url.hash}`;
    const current = `${location.pathname}${location.search}${location.hash}`;
    if (next !== current) history.replaceState(null, '', next);
  };

  const syncChipUi = (tabName: string) => {
    const chips = chipGroups.get(tabName);
    if (!chips) return;
    const selected = activeChip[tabName] ?? 'all';
    for (const c of chips) {
      const isCurrent = (c.dataset.apiChip ?? 'all') === selected;
      c.classList.toggle('is-active', isCurrent);
      c.setAttribute('aria-pressed', isCurrent ? 'true' : 'false');
    }
  };

  const applyFilter = (updateUrl = true) => {
    const query = (searchInput?.value ?? '').trim().toLowerCase();
    const chip = activeChip[activeTab] ?? 'all';
    const panel = panels.find((p) => p.dataset.apiPanel === activeTab);
    if (!panel) return;

    const items = [...panel.querySelectorAll<HTMLElement>(`[data-api-item="${activeTab}"]`)];
    let visible = 0;
    for (const item of items) {
      const catOk = chip === 'all' || item.dataset.apiCategory === chip;
      const textOk = !query || (item.dataset.apiSearchText ?? '').includes(query);
      const show = catOk && textOk;
      item.hidden = !show;
      if (show) visible += 1;
    }

    if (activeTab === 'properties') {
      for (const groupEl of panel.querySelectorAll<HTMLElement>('[data-api-prop-group]')) {
        const hasVisible = Boolean(
          groupEl.querySelector('tr[data-api-item="properties"]:not([hidden])'),
        );
        groupEl.hidden = !hasVisible;
      }
    }

    if (matchCountEl) {
      const template = matchCountEl.dataset.matchTemplate ?? '{visible} / {total}';
      matchCountEl.textContent = query || chip !== 'all'
        ? template.replace('{visible}', String(visible)).replace('{total}', String(items.length))
        : '';
    }
    if (emptyEl) {
      emptyEl.hidden = visible > 0;
    }
    if (updateUrl) syncUrl();
  };

  const activateTab = (next: string, focusTab = false, updateUrl = true) => {
    if (!next || next === activeTab) return;
    activeTab = next;
    for (const t of tabs) {
      const current = t.dataset.apiTab === activeTab;
      t.classList.toggle('is-active', current);
      t.setAttribute('aria-selected', current ? 'true' : 'false');
      t.tabIndex = current ? 0 : -1;
      if (current && focusTab) t.focus();
    }
    for (const panel of panels) {
      panel.hidden = panel.dataset.apiPanel !== activeTab;
    }
    applyFilter(updateUrl);
  };

  for (const [idx, tab] of tabs.entries()) {
    tab.addEventListener('click', () => {
      const next = tab.dataset.apiTab;
      if (next) activateTab(next);
    });
    tab.addEventListener('keydown', (event) => {
      let targetIdx = -1;
      if (event.key === 'ArrowRight') targetIdx = (idx + 1) % tabs.length;
      else if (event.key === 'ArrowLeft') targetIdx = (idx - 1 + tabs.length) % tabs.length;
      else if (event.key === 'Home') targetIdx = 0;
      else if (event.key === 'End') targetIdx = tabs.length - 1;
      if (targetIdx < 0) return;
      event.preventDefault();
      const next = tabs[targetIdx]?.dataset.apiTab;
      if (next) activateTab(next, true);
    });
  }

  for (const [tabName, chips] of chipGroups.entries()) {
    for (const chip of chips) {
      chip.addEventListener('click', () => {
        activeChip[tabName] = chip.dataset.apiChip ?? 'all';
        syncChipUi(tabName);
        applyFilter();
      });
    }
  }

  clearBtn?.addEventListener('click', () => {
    if (searchInput) searchInput.value = '';
    activeChip[activeTab] = 'all';
    syncChipUi(activeTab);
    applyFilter();
    searchInput?.focus();
  });

  searchInput?.addEventListener('input', () => applyFilter());

  // Hydrate initial filter state from URL query parameters (?tab=&cat=&q=).
  const params = new URLSearchParams(location.search);
  const paramTab = params.get('tab');
  const paramCat = params.get('cat');
  const paramQ = params.get('q');
  if (paramQ && searchInput) searchInput.value = paramQ;
  if (paramTab && tabs.some((t) => t.dataset.apiTab === paramTab)) {
    activateTab(paramTab, false, false);
  }
  if (paramCat) {
    const validChips = chipGroups.get(activeTab);
    if (validChips?.some((c) => c.dataset.apiChip === paramCat)) {
      activeChip[activeTab] = paramCat;
      syncChipUi(activeTab);
    }
  }
  applyFilter(false);

}

if (typeof document !== 'undefined') {
  initApiReferenceBrowser();
}
