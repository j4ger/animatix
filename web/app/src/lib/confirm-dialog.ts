export interface ConfirmDialogOptions {
  title: string;
  message: string;
  confirmLabel: string;
  cancelLabel: string;
  danger?: boolean;
}

export interface AlertDialogOptions {
  title: string;
  message: string;
  confirmLabel: string;
  danger?: boolean;
}

const FALLBACK_STYLES = `
.amx-dialog {
  max-width: min(26rem, calc(100vw - 32px));
  width: 100%;
  padding: 0;
  border: 1px solid var(--edge, rgba(255, 255, 255, 0.16));
  border-radius: 10px;
  background: var(--panel, #0d1118);
  color: var(--ink, #f5f2eb);
  box-shadow: 0 18px 48px var(--shadow, rgba(0, 0, 0, 0.55));
}
.amx-dialog::backdrop {
  background: color-mix(in srgb, var(--bg, #090b0f) 72%, transparent);
  backdrop-filter: blur(4px);
}
.amx-dialog-card { display: grid; gap: 12px; padding: 20px 22px; }
.amx-dialog-title { margin: 0; font-size: 1.12rem; line-height: 1.3; letter-spacing: -.02em; color: var(--ink); }
.amx-dialog-message { margin: 0; font-size: .9rem; line-height: 1.55; color: var(--muted); }
.amx-dialog-actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 10px; margin-top: 6px; }
.amx-dialog-btn {
  min-height: 36px; padding: 7px 14px; border-radius: 6px;
  border: 1px solid var(--edge); background: var(--surface); color: var(--ink);
  font: 550 .84rem/1.3 system-ui, sans-serif; cursor: pointer;
}
.amx-dialog-btn:hover { border-color: var(--accent); }
.amx-dialog-accept { background: var(--accent); border-color: var(--accent); color: var(--on-accent); }
.amx-dialog-accept:hover { filter: brightness(1.06); }
.amx-dialog[data-danger] .amx-dialog-accept {
  background: var(--error-surface); border-color: color-mix(in srgb, var(--error-text) 48%, var(--edge)); color: var(--error-text);
}
`;

interface DialogElements {
  dialog: HTMLDialogElement;
  title: HTMLHeadingElement;
  message: HTMLParagraphElement;
  cancel: HTMLButtonElement;
  accept: HTMLButtonElement;
}

let cached: DialogElements | undefined;
let active = false;

function ensureFallbackStyles() {
  if (document.body.classList.contains('project-page')) return;
  if (document.getElementById('amx-dialog-fallback-style')) return;
  const style = document.createElement('style');
  style.id = 'amx-dialog-fallback-style';
  style.textContent = FALLBACK_STYLES;
  document.head.append(style);
}

function getDialog(): DialogElements {
  if (cached && cached.dialog.isConnected) return cached;
  ensureFallbackStyles();

  const existing = document.querySelector<HTMLDialogElement>('dialog[data-confirm-dialog]');
  if (existing) existing.remove();

  const dialog = document.createElement('dialog');
  dialog.className = 'amx-dialog';
  dialog.setAttribute('data-confirm-dialog', '');
  dialog.setAttribute('aria-labelledby', 'amx-dialog-title');
  dialog.setAttribute('aria-describedby', 'amx-dialog-message');

  const card = document.createElement('div');
  card.className = 'amx-dialog-card';

  const title = document.createElement('h2');
  title.id = 'amx-dialog-title';
  title.className = 'amx-dialog-title';

  const message = document.createElement('p');
  message.id = 'amx-dialog-message';
  message.className = 'amx-dialog-message';

  const actions = document.createElement('div');
  actions.className = 'amx-dialog-actions';

  const cancel = document.createElement('button');
  cancel.type = 'button';
  cancel.className = 'amx-dialog-btn';
  cancel.setAttribute('data-confirm-cancel', '');

  const accept = document.createElement('button');
  accept.type = 'button';
  accept.className = 'amx-dialog-btn amx-dialog-accept';
  accept.setAttribute('data-confirm-accept', '');

  actions.append(cancel, accept);
  card.append(title, message, actions);
  dialog.append(card);
  document.body.append(dialog);

  cached = {dialog, title, message, cancel, accept};
  return cached;
}

function openModal(options: {
  title: string;
  message: string;
  confirmLabel: string;
  cancelLabel?: string;
  danger?: boolean;
}): Promise<boolean> {
  if (active) return Promise.resolve(false);
  active = true;

  const {dialog, title, message, cancel, accept} = getDialog();
  const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;

  title.textContent = options.title;
  message.textContent = options.message;
  accept.textContent = options.confirmLabel;

  const hasCancel = options.cancelLabel !== undefined;
  cancel.hidden = !hasCancel;
  cancel.textContent = options.cancelLabel ?? '';
  dialog.toggleAttribute('data-danger', Boolean(options.danger));

  return new Promise<boolean>(resolve => {
    const controller = new AbortController();
    const {signal} = controller;
    let settled = false;

    const finish = (confirmed: boolean) => {
      if (settled) return;
      settled = true;
      controller.abort();
      active = false;
      if (dialog.open) dialog.close();
      if (trigger?.isConnected && typeof trigger.focus === 'function') {
        trigger.focus({preventScroll: true});
      }
      resolve(confirmed);
    };

    accept.addEventListener('click', () => finish(true), {signal});
    cancel.addEventListener('click', () => finish(false), {signal});
    dialog.addEventListener('cancel', event => {
      event.preventDefault();
      finish(false);
    }, {signal});
    // Ignore a stale queued 'close' task from a prior close() on the reused <dialog>.
    dialog.addEventListener('close', () => {
      if (!dialog.open) finish(false);
    }, {signal});
    let backdropPointerDown = false;
    dialog.addEventListener('pointerdown', event => {
      backdropPointerDown = event.target === dialog;
    }, {signal});
    dialog.addEventListener('click', event => {
      if (backdropPointerDown && event.target === dialog) finish(false);
      backdropPointerDown = false;
    }, {signal});

    dialog.showModal();
    (hasCancel ? cancel : accept).focus({preventScroll: true});
  });
}

export function confirmDialog(options: ConfirmDialogOptions): Promise<boolean> {
  return openModal(options);
}

export async function alertDialog(options: AlertDialogOptions): Promise<void> {
  await openModal(options);
}
