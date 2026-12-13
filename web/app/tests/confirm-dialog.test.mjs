import assert from 'node:assert/strict';
import test from 'node:test';
import {confirmDialog} from '../src/lib/confirm-dialog.ts';

function fakeDom(t) {
  const connected = new Set();
  const byId = new Map();
  const pendingCloseTimers = [];

  class FakeElement extends EventTarget {
    constructor(tagName) {
      super();
      this.tagName = tagName.toUpperCase();
      this.attrs = new Map();
      this.children = [];
      this.className = '';
      this.textContent = '';
      this.hidden = false;
      this.open = false;
      this.type = '';
      this.focused = false;
    }

    get isConnected() {
      return connected.has(this);
    }

    setAttribute(name, value) {
      this.attrs.set(name, String(value));
      if (name === 'id') byId.set(String(value), this);
    }

    getAttribute(name) {
      return this.attrs.get(name) ?? null;
    }

    hasAttribute(name) {
      return this.attrs.has(name);
    }

    toggleAttribute(name, force) {
      const next = force === undefined ? !this.attrs.has(name) : Boolean(force);
      if (next) this.attrs.set(name, '');
      else this.attrs.delete(name);
      return next;
    }

    append(...nodes) {
      for (const node of nodes) {
        this.children.push(node);
        markConnected(node, this.isConnected || this === body || this === head);
      }
    }

    remove() {
      markConnected(this, false);
      body.children = body.children.filter(node => node !== this);
      head.children = head.children.filter(node => node !== this);
    }

    focus() {
      this.focused = true;
      doc.activeElement = this;
    }

    showModal() {
      this.open = true;
    }

    close() {
      if (!this.open) return;
      this.open = false;
      // HTMLDialogElement.close() queues an asynchronous 'close' event task.
      const task = () => this.dispatchEvent(new Event('close'));
      pendingCloseTimers.push(task);
    }
  }

  function markConnected(node, value) {
    if (value) connected.add(node);
    else connected.delete(node);
    for (const child of node.children ?? []) markConnected(child, value);
  }

  const trigger = new FakeElement('select');
  const head = new FakeElement('head');
  const body = new FakeElement('body');
  body.classList = {contains: () => false};
  connected.add(head);
  connected.add(body);
  connected.add(trigger);

  const doc = {
    body,
    head,
    activeElement: trigger,
    getElementById: id => byId.get(id) ?? null,
    createElement: tag => new FakeElement(tag),
    querySelector: selector => {
      if (selector === 'dialog[data-confirm-dialog]') {
        return body.children.find(el => el.tagName === 'DIALOG' && el.hasAttribute('data-confirm-dialog')) ?? null;
      }
      return null;
    },
  };

  const oldDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const oldHTMLElement = Object.getOwnPropertyDescriptor(globalThis, 'HTMLElement');
  Object.defineProperty(globalThis, 'document', {value: doc, configurable: true});
  Object.defineProperty(globalThis, 'HTMLElement', {value: FakeElement, configurable: true});

  t.after(() => {
    for (const node of [...body.children, ...head.children]) node.remove();
    if (oldDocument) Object.defineProperty(globalThis, 'document', oldDocument);
    else delete globalThis.document;
    if (oldHTMLElement) Object.defineProperty(globalThis, 'HTMLElement', oldHTMLElement);
    else delete globalThis.HTMLElement;
  });

  return {
    getDialog: () => doc.querySelector('dialog[data-confirm-dialog]'),
    flushCloseTasks: () => {
      while (pendingCloseTimers.length) pendingCloseTimers.shift()();
    },
  };
}

test('reused dialog ignores stale queued close task when reopened immediately', async t => {
  const dom = fakeDom(t);
  const first = confirmDialog({
    title: 'Replace scene?',
    message: 'Unsaved changes will be lost.',
    confirmLabel: 'Switch',
    cancelLabel: 'Cancel',
    danger: true,
  });
  const dialog = dom.getDialog();
  assert.ok(dialog);
  assert.equal(dialog.open, true);

  dialog.children[0].children[2].children[0].dispatchEvent(new Event('click'));
  assert.equal(await first, false);
  assert.equal(dialog.open, false);

  // Open a second prompt before the first close()'s queued 'close' task runs.
  const second = confirmDialog({
    title: 'Replace scene?',
    message: 'Unsaved changes will be lost.',
    confirmLabel: 'Switch',
    cancelLabel: 'Cancel',
    danger: true,
  });
  assert.equal(dialog.open, true);

  dom.flushCloseTasks();
  assert.equal(dialog.open, true);

  let settled = false;
  void second.then(() => { settled = true; });
  await Promise.resolve();
  assert.equal(settled, false);

  dialog.children[0].children[2].children[1].dispatchEvent(new Event('click'));
  assert.equal(await second, true);
  dom.flushCloseTasks();
  assert.equal(dialog.open, false);
});

test('external dialog.close() settles open confirmation as cancelled', async t => {
  const dom = fakeDom(t);
  const pending = confirmDialog({
    title: 'Reset scene?',
    message: 'Discard edits?',
    confirmLabel: 'Reset',
    cancelLabel: 'Cancel',
  });
  const dialog = dom.getDialog();
  assert.equal(dialog.open, true);

  dialog.close();
  assert.equal(dialog.open, false);
  dom.flushCloseTasks();
  assert.equal(await pending, false);
});
