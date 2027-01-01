// Adapted for Fuju.rs, including host messages, field shortcuts and accessibility patches.
// The page side of a Fuju application that a desktop application serves to the browser (Tryanks.Fuju.Web's
// RemoteBrowserServer): connects to the application over a WebSocket, applies what it sends with the page's core
// (fuju_domweb.core.js, loaded before this as a plain script) and sends the page's input back. The messages are those of
// Remote/RemoteProtocol.cs.
//
// The host element (id="fuju") carries the state as in a WebAssembly page: data-fuju-loading until the first frame has
// been applied, data-fuju-exited (with the reason in .fuju-exited) once the connection has ended, and the events
// fuju:first-frame and fuju:exit. Reloading the page connects again and opens a new window.

(() => {
  'use strict';

  const VERSION = 5;

  // From the application.
  const WELCOME = 1, WINDOW_CREATE = 2, WINDOW_DESTROY = 3, REQUEST_FRAME = 4, FRAME = 5, BITMAP = 6, TITLE = 7, CURSOR = 8,
    TEXT_INPUT = 9, FONT = 10, BYE = 11, LOG = 12, WINDOW_STATE = 13;
  const FRAME_HEADER = 16, BITMAP_HEADER = 20;

  // From the page.
  const HELLO = 1, CALLBACK = 2, FRAME_REFUSED = 3, LOCALE = 4;

  // The longest string a callback carries (RemoteProtocol.MaxPageString).
  const MAX_STRING = 16384;

  const core = globalThis.FujuDomWeb;
  const host = core.hostElement();
  const token = host.getAttribute('data-fuju-token') || new URLSearchParams(location.search).get('t') || '';
  let socket = null;
  let staged = [];
  let ended = false;
  let firstFrame = false;

  // The Fuju.rs host lets an application attach its own script to this page.
  // The port is scoped to this connection. Its payloads are opaque bytes.
  const APPLICATION = 128;
  const FIELD_SHORTCUTS = 129;
  const A11Y_PATCH = 130, ACCEPT_A11Y_PATCH = 1 << 24, ACCEPT_FADE_CLIP = 1 << 25;
  const fieldShortcuts = new Map();
  function postApplication(bytes) {
    if (!(bytes instanceof Uint8Array) || bytes.length >= 128 * 1024 ||
        ended || !socket || socket.readyState !== WebSocket.OPEN ||
        socket.bufferedAmount + bytes.length + 1 > 4 * 1024 * 1024) return false;
    const message = new Uint8Array(bytes.length + 1);
    message[0] = APPLICATION;
    message.set(bytes, 1);
    send(message.buffer);
    return true;
  }

  // ---- To the application ----

  function send(buffer) {
    if (socket && socket.readyState === WebSocket.OPEN) socket.send(buffer);
  }

  function sendCallback(slot, args, strings) {
    let size = 3 + args.length * 8 + 1;
    for (const s of strings) size += 4 + Math.min(s.length, MAX_STRING) * 2;
    const dv = new DataView(new ArrayBuffer(size));
    dv.setUint8(0, CALLBACK);
    dv.setUint8(1, slot);
    dv.setUint8(2, args.length);
    let p = 3;
    for (const a of args) {
      const n = Number(a);
      dv.setFloat64(p, Number.isFinite(n) ? n : 0, true);
      p += 8;
    }
    dv.setUint8(p++, strings.length);
    for (const s of strings) {
      const length = Math.min(s.length, MAX_STRING);
      dv.setUint32(p, length, true);
      p += 4;
      for (let i = 0; i < length; i++, p += 2) dv.setUint16(p, s.charCodeAt(i), true);
    }
    send(dv.buffer);
  }

  // The application answers no key synchronously, so the page decides which keys' own actions it prevents: those that
  // would move the page's focus out of the window or edit the hidden input that takes text, where Fuju acts on the key
  // itself (Tab, Enter, deleting, moving the caret, undo). Never during a composition.
  const PREVENTED = new Set(['Tab', 'Enter', 'NumpadEnter', 'Backspace', 'Delete', 'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown',
    'Home', 'End', 'PageUp', 'PageDown']);
  function keyPrevented(code, key, modifiers) {
    if (key === 'Process' || key === 'Dead') return false;
    if (core.isNativeFieldTarget(document.activeElement)) return fieldKeyPrevented(code, key);
    if (PREVENTED.has(code) || PREVENTED.has(key)) return true;
    const primary = core.isApple() ? (modifiers & 8) !== 0 : (modifiers & 2) !== 0;
    return primary && (code === 'KeyZ' || code === 'KeyY');
  }

  // A reserved key must prevent the native edit in this event turn. The
  // server checks the field and reservation version before running a handler.
  function reservation(id, code, key, modifiers) {
    const table = fieldShortcuts.get(id);
    if (!table || key === 'Process' || key === 'Dead') return 0;
    const normal = (s) => s === ' ' ? 'space' : s.replace(/[A-Z]/g, c => c.toLowerCase());
    return table.keys.some(k => k.key && k.modifiers === (modifiers & 15) &&
      (k.physical ? code === k.key : normal(k.key) === normal(key))) ? table.version : 0;
  }

  core.port = {
    call(slot, ...args) {
      const strings = staged;
      staged = [];
      if (slot === core.TEXT_FIELD) return reportField(args, strings);
      let reserved = 0;
      if (slot === core.KEY && strings.length === 2 && core.isNativeFieldTarget(document.activeElement)) {
        const id = Number(document.activeElement.getAttribute('data-fuju-field'));
        if (args[1] === 0) reserved = reservation(id, strings[0], strings[1], args[4]);
        args.push(id, reserved);
      }
      sendCallback(slot, args, strings);
      if (slot === core.DROP) {
        const w = core.windows.get(args[0]) || core.popups.get(args[0]);
        return w && w.drag ? w.drag.effect : 0;
      }
      if (slot === core.RESIZE) reportViewport(args[0]);
      if (slot === core.KEY && args[1] === 0 && strings[0] === 'Tab') holdKeys();
      if (slot === core.POINTER && args[1] === core.DOWN && holdAfterPointer) holdKeys();
      if (slot === core.POINTER) holdAfterPointer = false;
      return reserved || (slot === core.KEY && strings.length === 2 && keyPrevented(strings[0], strings[1], args[4])) ? 1 : 0;
    },
    writeStrings(strings) {
      staged = strings.slice();
      return true;
    },
    writeBytes() {
      return false;
    },
  };

  // ==== Native text fields (Remote/RemoteTextFields.cs, which says what the counts are for) ====

  const FIELD_CREATE = 20, FIELD_UPDATE = 21, FIELD_TEXT = 22, FIELD_SELECTION = 23, FIELD_FOCUS = 24, FIELD_DESTROY = 25,
    SYNCED = 26, FIELD_REFUSED = 27;
  const SYNC = 20; // from the page
  // The most edits of a field kept for the application to read; a text set on older ones keeps what the page holds.
  const FIELD_LOG = 512;
  let fieldReports = 0;     // the field reports sent, which number them
  let fieldFocusReport = 0; // the number of the last report of a field's focus
  // Per field: the texts the application has set, the text as reported, the edits it has not read yet (each with
  // what it removed, to be undone), the number of the field's last report and of the last edit no longer kept.
  const fieldStates = new Map();

  function newFieldState() {
    return { texts: 0, text: '', log: [], last: 0, lost: 0 };
  }

  function fieldState(id) {
    let s = fieldStates.get(id);
    if (!s) fieldStates.set(id, s = newFieldState());
    return s;
  }

  // Unreserved editing keys stay in the native field. Tab moves the application's focus.
  function fieldKeyPrevented(code, key) {
    return code === 'Tab' || key === 'Tab';
  }

  // A field's callback from the core: numbered and stamped with the texts set, each edit kept until the application
  // has read it; an insertion longer than a callback's string goes as several edits, never splitting a surrogate pair.
  // Answers 1, taken: an application that gives a report up says so later (FIELD_REFUSED).
  function reportField(args, strings) {
    const [id, kind, a, b] = args;
    const s = fieldState(id);
    const send = (x, y, length, text) => {
      const number = ++fieldReports;
      if (kind === 2) fieldFocusReport = number;
      else s.last = number;
      sendCallback(core.TEXT_FIELD, [id, kind, x, y, length, number, s.texts], text === null ? [] : [text]);
      return number;
    };
    if (kind !== 0) {
      send(a, b, 0, null);
      return 1;
    }
    const inserted = strings[0] || '';
    let removed = s.text.slice(a, a + b), removedLength = b, at = a, from = 0;
    s.text = s.text.slice(0, a) + inserted + s.text.slice(a + b);
    do {
      let to = Math.min(inserted.length, from + MAX_STRING);
      if (to < inserted.length && to > from + 1 && (inserted.charCodeAt(to - 1) & 0xfc00) === 0xd800) to--;
      const piece = inserted.slice(from, to);
      s.log.push({ number: send(at, removedLength, piece.length, piece), start: at, removed, inserted: piece });
      if (s.log.length > FIELD_LOG) s.lost = s.log.shift().number;
      at += piece.length;
      removed = '';
      removedLength = 0;
      from = to;
    } while (from < inserted.length);
    return 1;
  }

  // Reports a field's callback the core queued while it was busy, stamped as it was made.
  function flushFieldReports() {
    while (core.queue.length > 0 && core.busy === 0) core.deliver(core.queue.shift());
  }

  // What the application has read needs no undoing.
  function fieldRead(s, seen) {
    while (s.log.length > 0 && s.log[0].number <= seen) s.log.shift();
  }

  // Where a position of `before` is in `after`, which changed one part of it, as the core maps a report onto text it
  // was not made on (TextEditorNode's MapThroughRewrite): before the changed part it stays, after it it keeps its distance
  // from the end, and inside it it keeps its offset, within the part that replaced it.
  function mapThrough(before, after, position) {
    const common = Math.min(before.length, after.length);
    let prefix = 0, suffix = 0;
    while (prefix < common && before.charCodeAt(prefix) === after.charCodeAt(prefix)) prefix++;
    if (position <= prefix) return position;
    while (suffix < common - prefix && before.charCodeAt(before.length - 1 - suffix) === after.charCodeAt(after.length - 1 - suffix)) suffix++;
    const fromEnd = before.length - position;
    return fromEnd <= suffix ? after.length - fromEnd : Math.min(position, after.length - suffix);
  }

  // Text the application set, its `texts`th, having read the page's reports up to `seen`. Edits of the field it had not
  // read stay: each is made again on the application's text, its place mapped as the core maps a report made on older
  // text, and the page reports the result, and the selection, as an edit of the application's text. Setting the text
  // ends a composition: what was composed that the application had not read stays as typed text.
  function setFieldText(id, texts, seen, text) {
    flushFieldReports();
    const s = fieldState(id);
    fieldRead(s, seen);
    const unread = s.log, lost = seen < s.lost, unreadReports = s.last > seen;
    const f = core.fields.get(id);
    s.texts = texts;
    s.log = [];
    s.text = text;
    if (!unreadReports || !f || f.disposed || !f.el) {
      core.guard(() => core.setFieldText(id, text));
      return;
    }
    const held = f.el.value;
    let [anchor, caret] = core.getFieldSelection(f.el);
    let next = held;
    if (!lost) {
      // What the application had read: what the page holds without the edits it had not.
      let base = held;
      for (let i = unread.length - 1; i >= 0; i--) {
        const e = unread[i];
        base = base.slice(0, e.start) + e.removed + base.slice(e.start + e.inserted.length);
      }
      next = text;
      for (const e of unread) {
        const start = mapThrough(base, next, e.start);
        const end = Math.max(start, mapThrough(base, next, e.start + e.removed.length));
        next = next.slice(0, start) + e.inserted + next.slice(end);
        base = base.slice(0, e.start) + e.inserted + base.slice(e.start + e.removed.length);
      }
      anchor = mapThrough(held, next, anchor);
      caret = mapThrough(held, next, caret);
    }
    core.guard(() => {
      core.setFieldText(id, text);
      f.suppressSelection = true;
      if (f.el.value !== next) f.el.value = next;
      core.setFieldSelectionDom(f.el, anchor, caret);
      f.suppressSelection = false;
    });
    // The application's selection was of its text: the field's is reported, as is what it holds if that differs.
    f.selStart = f.selEnd = -1;
    if (f.value !== next) core.reportFieldDiff(f);
    else core.reportFieldSelection(f);
  }

  // The application gave up the edit it read last and set no text: its text is the one the edit was made on, found by
  // undoing the edit and those after it, which are then made again on that text. An edit no longer kept stays.
  function refuseEdit(id, texts, seen) {
    flushFieldReports();
    const s = fieldState(id), f = core.fields.get(id);
    if (!f || f.disposed || !f.el) return;
    let base = f.el.value;
    const at = s.log.findIndex((e) => e.number === seen);
    for (let i = s.log.length - 1; at >= 0 && i >= at; i--) {
      const e = s.log[i];
      base = base.slice(0, e.start) + e.removed + base.slice(e.start + e.inserted.length);
    }
    setFieldText(id, texts, seen, base);
  }

  function readField(dv, buffer, kind) {
    const id = dv.getInt32(1, true);
    switch (kind) {
    case FIELD_CREATE:
      fieldStates.set(id, newFieldState());
      core.guard(() => core.createField(id, dv.getInt32(5, true), dv.getInt32(9, true)));
      return null;
    case FIELD_UPDATE: {
      const purpose = dv.getUint8(5), flags = dv.getUint16(6, true), lengthLimit = dv.getInt32(8, true), weight = dv.getUint16(12, true);
      const fg = dv.getUint32(14, true), selection = dv.getUint32(18, true), caretColor = dv.getUint32(22, true), alignment = dv.getUint8(26);
      const fontSize = dv.getFloat32(27, true), lineHeight = dv.getFloat32(31, true), letterSpacing = dv.getFloat32(35, true);
      const [family, languageAt] = readString(dv, 39), [language, featuresAt] = readString(dv, languageAt);
      const [features, variationsAt] = readString(dv, featuresAt), [variations] = readString(dv, variationsAt);
      core.guard(() => core.updateField(id, purpose, flags, lengthLimit, weight, fg, selection, caretColor, alignment, fontSize, lineHeight,
        family, language, letterSpacing, features, variations));
      return null;
    }
    case FIELD_TEXT: {
      const length = dv.getInt32(13, true);
      if (length < 0 || 17 + length * 2 > buffer.byteLength) throw new Error('A text shorter than it says');
      const units = new Uint16Array(buffer.slice(17, 17 + length * 2));
      let text = '';
      for (let i = 0; i < units.length; i += 8192) text += String.fromCharCode.apply(null, units.subarray(i, i + 8192));
      setFieldText(id, dv.getInt32(5, true), dv.getInt32(9, true), text);
      return null;
    }
    case FIELD_REFUSED:
      refuseEdit(id, dv.getInt32(5, true), dv.getInt32(9, true));
      return null;
    case FIELD_SELECTION: {
      const s = fieldState(id), seen = dv.getInt32(5, true);
      fieldRead(s, seen);
      // The user has moved the selection or edited since the application read the field: theirs stays.
      if (s.last <= seen) core.guard(() => core.setFieldSelection(id, dv.getInt32(9, true), dv.getInt32(13, true)));
      return null;
    }
    case FIELD_FOCUS: {
      const seen = dv.getInt32(5, true);
      fieldRead(fieldState(id), seen);
      // The user has moved the focus between fields since the application read it: theirs stays.
      if (fieldFocusReport <= seen) core.guard(() => core.setFieldFocused(id, dv.getUint8(9) !== 0));
      return null;
    }
    case FIELD_DESTROY:
      fieldStates.delete(id);
      fieldShortcuts.delete(id);
      core.guard(() => core.destroyField(id));
      return null;
    case SYNCED:
      // Out of the message's handling, where the core would queue the keys' callbacks until after the last of them.
      setTimeout(() => releaseKeys(id), 0);
      return null;
    default:
      throw new Error('A message of an unknown kind: ' + kind);
    }
  }

  // ---- Keys typed while the application moves the focus ----
  //
  // Tab moves Fuju's focus in the application, a round trip away; the page's focus follows when the application says
  // so. Keys typed in between would act where the page's focus still is (the field Tab left), so from Tab until the
  // application answers a sync sent after it (it has acted on the key and sent the focus it moved), for at most
  // HOLD_LIMIT, the page's keys are held, and then dispatched again where the focus is: to the field Fuju focused, or
  // to the element that has the page's focus. The page dispatches them as its own events, which the browser gives no
  // default action, so in a field the page applies a key's editing itself: a character, Backspace, Delete, and Enter in
  // a multiline field. A Tab among them holds the keys after it again.
  //
  // A press in a window moves Fuju's focus as well, and an editor Fuju draws takes text in its hidden input only once
  // the application has focused it, so the keys after a press are held in the same way, from the press's message on;
  // not after a press in a native field, which the browser focuses at once and whose keys need no wait.

  const HOLD_LIMIT = 1000;
  let hold = null;     // { number, keys: [{ type, init }], timer }
  let syncs = 0;       // the syncs sent, which number them
  let replaying = false;

  function holdKeys() {
    if (hold) return;
    const number = ++syncs;
    hold = { number, keys: [], timer: setTimeout(() => releaseKeys(number), HOLD_LIMIT) };
    const dv = new DataView(new ArrayBuffer(5));
    dv.setUint8(0, SYNC);
    dv.setInt32(1, number, true);
    send(dv.buffer);
  }

  function heldKey(e) {
    if (!hold || replaying || e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    hold.keys.push({
      type: e.type,
      init: {
        key: e.key, code: e.code, location: e.location, repeat: e.repeat, shiftKey: e.shiftKey, ctrlKey: e.ctrlKey,
        altKey: e.altKey, metaKey: e.metaKey, bubbles: true, cancelable: true, composed: true,
      },
    });
  }
  window.addEventListener('keydown', heldKey, true);
  window.addEventListener('keyup', heldKey, true);

  let holdAfterPointer = false; // the press being reported is not in a native field
  window.addEventListener('pointerdown', (e) => { holdAfterPointer = !core.isNativeFieldTarget(e.target); }, true);

  function releaseKeys(number) {
    if (!hold || hold.number !== number) return;
    clearTimeout(hold.timer);
    const keys = hold.keys;
    hold = null;
    for (let i = 0; i < keys.length; i++) {
      if (hold) {
        hold.keys.push(...keys.slice(i));
        return;
      }
      // Not inside core.guard, which would queue the key's callback until after the loop, and a Tab's hold with it.
      replayKey(keys[i]);
    }
  }

  function replayKey(k) {
    let field = null;
    for (const f of core.fields.values()) {
      if (f.focused && !f.disposed && f.el && f.el.isConnected && document.activeElement === f.el) field = f;
    }
    const target = field ? field.el : (document.activeElement || document.body);
    const e = new KeyboardEvent(k.type, k.init);
    replaying = true;
    try {
      target.dispatchEvent(e);
    } finally {
      replaying = false;
    }
    if (k.type !== 'keydown' || e.defaultPrevented || !editable(target, field)) return;
    const { key, ctrlKey, metaKey } = k.init;
    if (!ctrlKey && !metaKey && Array.from(key).length === 1) document.execCommand('insertText', false, key);
    else if (key === 'Backspace') document.execCommand('delete');
    else if (key === 'Delete') document.execCommand('forwardDelete');
    else if (key === 'Enter' && target.tagName === 'TEXTAREA') document.execCommand('insertLineBreak');
  }

  // A field Fuju focused, or the input that takes the text of an editor Fuju draws; not a field Fuju has not focused.
  function editable(el, field) {
    if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) || el.readOnly || el.disabled) return false;
    return !!field || !core.isNativeFieldTarget(el);
  }

  // ==== End of native text fields ====

  // ---- From the application, applied in order; registering a face holds what follows until the page has it ----

  const queue = [];
  let pumping = false;

  async function pump() {
    pumping = true;
    while (queue.length > 0 && !ended) {
      const message = queue.shift();
      try {
        const wait = handle(message);
        if (wait) await wait;
      } catch (e) {
        console.error('Fuju: a message from the application could not be applied.', e);
      }
    }
    pumping = false;
  }

  function readString(dv, at) {
    const length = dv.getUint16(at, true);
    let s = '';
    for (let i = 0; i < length; i++) s += String.fromCharCode(dv.getUint16(at + 2 + i * 2, true));
    return [s, at + 2 + length * 2];
  }

  function readFace(dv, at) {
    let family, url;
    [family, at] = readString(dv, at);
    [url, at] = readString(dv, at);
    const isVariable = dv.getUint8(at) !== 0;
    const minWeight = dv.getFloat32(at + 1, true), maxWeight = dv.getFloat32(at + 5, true);
    const weight = dv.getUint16(at + 9, true), italic = dv.getUint8(at + 11) !== 0;
    const status = core.registerFont(family, new URL(url, location.href).href, isVariable, minWeight, maxWeight, weight, italic, host.fujuDeferredFonts?.has(family))
      .then((s) => { if (s !== 0) console.warn('Fuju: the face ' + family + ' could not be registered.'); });
    return [status, at + 12];
  }

  function handle(buffer) {
    const dv = new DataView(buffer);
    const kind = dv.getUint8(0);
    if (kind >= FIELD_CREATE && kind <= 29) return readField(dv, buffer, kind);
    if (kind >= 40 && kind <= 59) return services(buffer, kind);
    switch (kind) {
    case FIELD_SHORTCUTS: {
      const id = dv.getInt32(1, true), version = dv.getInt32(5, true), count = dv.getInt32(9, true);
      const keys = [];
      let at = 13;
      for (let i = 0; i < count; ++i) {
        const modifiers = dv.getUint8(at++), physical = dv.getUint8(at++);
        const [key, end] = readString(dv, at);
        keys.push({ modifiers, physical, key });
        at = end;
      }
      if (keys.length) fieldShortcuts.set(id, { version, keys });
      else fieldShortcuts.delete(id);
      return null;
    }
    case APPLICATION:
      host.dispatchEvent(new CustomEvent('fuju:message', { bubbles: true, detail: new Uint8Array(buffer, 1) }));
      return null;
    case WELCOME: {
      const count = dv.getUint16(3, true);
      const faces = [];
      let at = 5;
      for (let i = 0; i < count; i++) {
        let face;
        [face, at] = readFace(dv, at);
        faces.push(face);
      }
      return Promise.all(faces);
    }
    case FONT:
      return readFace(dv, 1)[0];
    case WINDOW_CREATE: {
      const id = dv.getInt32(1, true), flags = dv.getUint8(5);
      const width = dv.getFloat32(6, true), height = dv.getFloat32(10, true);
      const [title] = readString(dv, 14);
      const m = core.guard(() => core.createWindow(id, title, width, height, flags));
      core.deliver(() => core.call(core.RESIZE, id, m[0], m[1], m[2], m[3], m[4]));
      if (m[5]) core.deliver(() => core.call(core.FOCUS, id, 1));
      return null;
    }
    case WINDOW_DESTROY:
      core.guard(() => core.destroyWindow(dv.getInt32(1, true)));
      return null;
    case REQUEST_FRAME: {
      const id = dv.getInt32(1, true), delay = dv.getFloat32(5, true);
      if (delay > 0) core.requestFrameAfter(id, delay);
      else core.requestFrame(id);
      return null;
    }
    case FRAME: {
      const surface = dv.getInt32(4, true), opsLength = dv.getInt32(8, true), stringChars = dv.getInt32(12, true);
      const stringsAt = (FRAME_HEADER + opsLength + 1) & ~1;
      if (opsLength < 0 || stringChars < 0 || stringsAt + stringChars * 2 > buffer.byteLength) throw new Error('A frame shorter than it says');
      const applied = core.guard(() =>
        core.applyFrame(surface, new Uint8Array(buffer), FRAME_HEADER, opsLength, new Uint16Array(buffer, stringsAt, stringChars)));
      if (!applied) {
        const refusal = new DataView(new ArrayBuffer(5));
        refusal.setUint8(0, FRAME_REFUSED);
        refusal.setInt32(1, surface, true);
        send(refusal.buffer);
      } else if (!firstFrame) {
        firstFrame = true;
        host.removeAttribute('data-fuju-loading');
        host.dispatchEvent(new CustomEvent('fuju:first-frame', { bubbles: true, detail: { time: performance.now() } }));
      }
      return null;
    }
    case BITMAP: {
      const surface = dv.getInt32(4, true), bitmap = dv.getInt32(8, true);
      const width = dv.getInt32(12, true), height = dv.getInt32(16, true);
      if (width <= 0 || height <= 0 || BITMAP_HEADER + width * height * 4 > buffer.byteLength) throw new Error('A bitmap shorter than it says');
      core.guard(() => core.uploadBitmap(surface, bitmap, width, height, new Uint8Array(buffer, BITMAP_HEADER, width * height * 4)));
      return null;
    }
    case TITLE:
      core.setTitle(dv.getInt32(1, true), readString(dv, 5)[0]);
      return null;
    case WINDOW_STATE:
      core.guard(() => core.setState(dv.getInt32(1, true), dv.getUint8(5)));
      return null;
    case CURSOR:
      core.setCursor(dv.getInt32(1, true), dv.getUint8(5));
      return null;
    case TEXT_INPUT:
      core.guard(() => core.setTextInput(dv.getInt32(1, true), dv.getUint8(5), dv.getUint8(6),
        dv.getFloat32(7, true), dv.getFloat32(11, true), dv.getFloat32(15, true), dv.getFloat32(19, true)));
      return null;
    case LOG: {
      const level = dv.getUint8(1), [text] = readString(dv, 2);
      if (level >= 3) console.error(text);
      else if (level === 1) console.warn(text);
      else console.log(text);
      return null;
    }
    case BYE:
      end(readString(dv, 1)[0]);
      return null;
    case POPUP_CREATE: case POPUP_MOVE: case POPUP_SHOW: case POPUP_DESTROY: case A11Y_SYNC: case A11Y_PATCH: case A11Y_DESTROY:
      return handleSurface(kind, dv, buffer);
    default:
      throw new Error('A message of an unknown kind: ' + kind);
    }
  }

  // ---- Popups and the accessibility mirror (RemoteProtocol.cs, kinds 30 to 39 each way) ----
  //
  // A popup is placed by the application, which knows where its owner is because the page reports where each window's
  // surface is in the viewport (on creation, on a resize, when the viewport changes). The mirror is the window's
  // accessibility tree as JSON, reconciled by the core as in WebAssembly.

  const POPUP_CREATE = 30, POPUP_MOVE = 31, POPUP_SHOW = 32, POPUP_DESTROY = 33, A11Y_SYNC = 34, A11Y_DESTROY = 35;
  const WINDOW_VIEWPORT = 30;
  const utf16 = new TextDecoder('utf-16le');

  function reportViewport(id) {
    const w = core.windows.get(id);
    if (!w || w.closed || w.isPopup) return;
    const r = core.viewportRect(id);
    const dv = new DataView(new ArrayBuffer(1 + 4 + 6 * 8));
    dv.setUint8(0, WINDOW_VIEWPORT);
    dv.setInt32(1, id, true);
    for (let i = 0; i < 6; i++) dv.setFloat64(5 + i * 8, Number.isFinite(r[i]) ? r[i] : 0, true);
    send(dv.buffer);
  }

  let viewportPending = false;
  function viewportChanged() {
    if (viewportPending) return;
    viewportPending = true;
    requestAnimationFrame(() => {
      viewportPending = false;
      for (const id of core.windows.keys()) reportViewport(id);
    });
  }
  window.addEventListener('resize', viewportChanged);
  if (window.visualViewport) window.visualViewport.addEventListener('resize', viewportChanged);

  // Keep the last server data separate from DOM state. A full sync also
  // replaces this index on recovery, including the synthetic root (0:0).
  function indexTree(w, root) {
    const nodes = new Map();
    function visit(node) {
      nodes.set(core.a11yKey(w, node), node);
      if (node.children) node.children.forEach(visit);
    }
    visit(root);
    w.a11ySnapshot = nodes;
    return root;
  }

  function patchTree(w, patch) {
    const nodes = w.a11ySnapshot;
    const lookup = key => {
      const node = nodes.get(key);
      if (!node) throw new Error('Unknown accessibility node ' + key);
      return node;
    };
    const layoutOnly = !(patch.set.length || patch.remove.length || patch.order.length);
    const placed = node => {
      if (layoutOnly) core.a11yBounds(w.a11yNodes.get(core.a11yKey(w, node)), node);
    };
    // A shift applies to the old set of siblings. Each offset is exact in
    // the same single precision as the server's parent-relative geometry.
    for (const [parent, x, y] of patch.shift) {
      for (const child of lookup(parent).children) {
        child.bounds[0] = Math.fround(Math.fround(child.bounds[0]) + Math.fround(x));
        child.bounds[1] = Math.fround(Math.fround(child.bounds[1]) + Math.fround(y));
        placed(child);
      }
    }
    for (const [key, x, y, width, height] of patch.bounds) {
      const node = lookup(key);
      node.bounds = [x, y, width, height];
      placed(node);
    }
    if (layoutOnly) return null;

    // Parents keep references to their children. Replace all properties in
    // place, including the disappearance of optional values and attributes.
    for (const node of patch.set) {
      const key = core.a11yKey(w, node);
      const saved = nodes.get(key);
      if (saved) {
        for (const name of Object.keys(saved)) if (name !== 'children') delete saved[name];
        Object.assign(saved, node);
      } else nodes.set(key, node);
    }
    for (const [parent, children] of patch.order) lookup(parent).children = children.map(lookup);
    for (const key of patch.remove) nodes.delete(key);
    return lookup('0:0');
  }

  function handleSurface(kind, dv, buffer) {
    const id = dv.getInt32(1, true);
    switch (kind) {
    case POPUP_CREATE: {
      const ownerId = dv.getInt32(5, true);
      const left = dv.getFloat32(9, true), top = dv.getFloat32(13, true), width = dv.getFloat32(17, true), height = dv.getFloat32(21, true);
      const zIndex = dv.getInt32(25, true), opaque = dv.getUint8(29);
      const m = core.guard(() => core.createPopup(id, ownerId, left, top, width, height, zIndex, opaque));
      if (m) core.deliver(() => core.call(core.RESIZE, id, m[0], m[1], m[2], m[3], m[4]));
      break;
    }
    case POPUP_MOVE: {
      const m = core.guard(() => core.movePopup(id, dv.getFloat32(5, true), dv.getFloat32(9, true), dv.getFloat32(13, true), dv.getFloat32(17, true)));
      if (m) core.deliver(() => core.call(core.RESIZE, id, m[0], m[1], m[2], m[3], m[4]));
      break;
    }
    case POPUP_SHOW:
      core.showPopup(id);
      break;
    case POPUP_DESTROY:
      core.guard(() => core.destroyPopup(id));
      break;
    case A11Y_SYNC:
    case A11Y_PATCH: {
      const seen = dv.getInt32(5, true), units = dv.getInt32(9, true);
      if (units < 0 || 13 + units * 2 > buffer.byteLength) throw new Error('An accessibility tree shorter than it says');
      const w = core.windows.get(id);
      if (w && !w.closed && !w.isPopup) {
        const data = JSON.parse(utf16.decode(new Uint8Array(buffer, 13, units * 2)));
        const tree = kind === A11Y_SYNC ? indexTree(w, data) : patchTree(w, data);
        if (!tree) break;
        // A tree made before the application read the user's move of the focus into a field leaves the page's focus
        // where the user put it, as a field's focus does (FIELD_FOCUS).
        const keepFocus = fieldFocusReport > seen;
        core.guard(() => core.a11ySync(w, tree, keepFocus));
      }
      break;
    }
    case A11Y_DESTROY: {
      const w = core.windows.get(id);
      if (w) core.guard(() => core.a11yDestroy(w));
      break;
    }
    }
    return null;
  }

  // ==== The page's services: clipboard, files, links (RemoteServices.cs; message kinds 40 to 59) ====
  // What a person at this browser asks the application for happens here, in this browser: its clipboard, its file
  // pickers and the files they give, and its tabs. The application asks with a request number; each request is answered
  // once, a long answer in parts that stay within the 64 KB the application takes from a page.

  const CLIPBOARD_WRITE = 40, CLIPBOARD_READ = 41, OPEN_URI = 42, FILE_PICK = 43, FILE_CANCEL = 44, FILE_OPEN_READ = 45,
    FILE_READ = 46, FILE_RELEASE = 47, FILE_OPEN_WRITE = 48, FILE_WRITE = 49, FILE_CLOSE = 50, FOLDER_LIST = 51,
    FOLDER_CREATE_FILE = 52, DOWNLOAD_OPEN = 53, ENABLE_DROP = 54, READ_DROP = 55, DROP_EFFECT = 56,
    CLIPBOARD_FILES = 57, CLIPBOARD_WRITE_IMAGE = 58;
  const CLIPBOARD_ANSWER = 40, FILE_ANSWER = 41, FILE_DATA = 42, URI_ANSWER = 43, PAGE_FEATURES = 44;
  // UTF-16 units per part of a long answer (RemoteProtocol.MaxPageMessage less the header).
  const PART_UNITS = 30000;

  function readLong(buffer, at) {
    const length = new DataView(buffer).getUint32(at, true);
    return [utf16.decode(new Uint8Array(buffer, at + 4, length * 2)), at + 4 + length * 2];
  }

  // A long text in parts: each message is the header (written by head) and up to PART_UNITS units of the text.
  function sendParts(headerSize, text, head) {
    let at = 0;
    do {
      const count = Math.min(PART_UNITS, text.length - at);
      const buffer = new ArrayBuffer(headerSize + count * 2);
      head(new DataView(buffer), at + count >= text.length);
      const units = new Uint16Array(buffer, headerSize, count);
      for (let i = 0; i < count; i++) units[i] = text.charCodeAt(at + i);
      send(buffer);
      at += count;
    } while (at < text.length);
  }

  // The longest answers the application takes (RemoteServices.MaxClipboardChars, MaxAnswerChars); a longer one is refused
  // here rather than ending the connection there.
  const MAX_CLIPBOARD = 8 * 1024 * 1024, MAX_ANSWER = 4 * 1024 * 1024;

  function clipboardAnswer(request, status, text) {
    if (text && text.length > MAX_CLIPBOARD) {
      console.warn('The clipboard holds more text than the application takes; the paste is refused.');
      status = 0;
      text = '';
    }
    sendParts(8, text || '', (dv, last) => {
      dv.setUint8(0, CLIPBOARD_ANSWER);
      dv.setUint8(1, status);
      dv.setUint8(2, last ? 1 : 0);
      dv.setUint32(4, request, true);
    });
  }

  function fileAnswer(request, status, handle, number, text) {
    if (text && text.length > MAX_ANSWER) {
      status = -1;
      text = 'More entries than the application takes at once.';
    }
    sendParts(24, text || '', (dv, last) => {
      dv.setUint8(0, FILE_ANSWER);
      dv.setUint8(1, last ? 1 : 0);
      dv.setUint32(4, request, true);
      dv.setInt32(8, status, true);
      dv.setInt32(12, handle, true);
      dv.setFloat64(16, number, true);
    });
  }

  function uriAnswer(request, opened) {
    const dv = new DataView(new ArrayBuffer(8));
    dv.setUint8(0, URI_ANSWER);
    dv.setUint8(1, opened ? 1 : 0);
    dv.setUint32(4, request, true);
    send(dv.buffer);
  }

  // The page's file pickers; a page under test can ask for the <input> and the download (FujuDomWebDebug.filePickers =
  // 'input'), which a browser driven by a test can answer where the File System Access API's pickers cannot.
  function pickerFeatures() {
    const debug = globalThis.FujuDomWebDebug;
    if (debug && debug.filePickers === 'input') return 0;
    return (typeof globalThis.showOpenFilePicker === 'function' ? 1 : 0) |
      (typeof globalThis.showSaveFilePicker === 'function' ? 2 : 0) |
      (typeof globalThis.showDirectoryPicker === 'function' ? 4 : 0);
  }

  function sendFeatures() {
    const dv = new DataView(new ArrayBuffer(8));
    dv.setUint8(0, PAGE_FEATURES);
    dv.setUint32(4, pickerFeatures(), true);
    send(dv.buffer);
  }

  // The core reports a file request's end through its file callback; here that becomes a FILE_ANSWER, its text whole.
  let serviceStrings = null;
  const portCall = core.port.call, portWriteStrings = core.port.writeStrings;
  core.port.writeStrings = (strings) => {
    serviceStrings = strings.slice();
    return true;
  };
  core.port.call = (slot, ...args) => {
    const strings = serviceStrings;
    serviceStrings = null;
    if (slot === core.FILE) {
      fileAnswer(args[0], args[1], args[2], args[3], strings && args[4] > 0 ? strings[0] : '');
      return 0;
    }
    if (strings) portWriteStrings(strings);
    return portCall(slot, ...args);
  };

  // Clipboard. A paste the user starts with the key (Ctrl+V, Command+V, Shift+Insert) answers the read the application
  // makes for it: the key goes to the application, and the browser's paste event, which follows the key at once, carries
  // the clipboard's text and files, without a prompt and over plain HTTP as well. A paste from the browser's menu reaches the
  // application as its paste command (the core's), and a native field pastes as the browser does unless the application
  // takes its pastes.
  document.addEventListener('paste', (e) => {
    if (!core.pasteKey || core.isNativeFieldTarget(e.target)) return;
    core.pasteKey = false;
    core.rememberPaste(e);
    e.preventDefault();
    e.stopPropagation();
  }, true);

  function clipboardRead(request, kind) {
    core.readClipboard(kind).then(
      (text) => clipboardAnswer(request, text === null ? 0 : 1, text || ''),
      () => clipboardAnswer(request, 0, ''));
  }

  function clipboardWrite(request, text, html) {
    core.forgetPaste();
    const done = (ok) => clipboardAnswer(request, ok ? 2 : 0, '');
    const command = () => done(core.copyCommand(text, html) > 0);
    const clipboard = navigator.clipboard;
    if (clipboard && html !== null && clipboard.write && globalThis.ClipboardItem) {
      const item = new ClipboardItem({
        'text/plain': new Blob([text], { type: 'text/plain' }),
        'text/html': new Blob([html], { type: 'text/html' }),
      });
      clipboard.write([item]).then(() => done(true), command);
    } else if (clipboard && clipboard.writeText) {
      clipboard.writeText(text).then(() => done(true), command);
    } else {
      command();
    }
  }

  // Links: a web address in a new tab, without an opener or a referrer; the browser opens one only while the user's
  // gesture is recent, and the application learns when it did not. Another scheme goes to the browser's handler.
  function openUri(url) {
    const scheme = url.slice(0, url.indexOf(':') + 1).toLowerCase();
    if (scheme === 'javascript:' || (navigator.userActivation && !navigator.userActivation.isActive)) return false;
    if (scheme === 'http:' || scheme === 'https:') {
      const opened = window.open('', '_blank');
      if (!opened) return false;
      try {
        opened.opener = null;
        opened.location.href = url;
      } catch (_) {
        try { opened.close(); } catch (__) { /* gone */ }
        return false;
      }
      return true;
    }
    let frame = core.uriFrame;
    if (!frame || !frame.isConnected) {
      frame = core.uriFrame = document.createElement('iframe');
      frame.setAttribute('aria-hidden', 'true');
      frame.tabIndex = -1;
      frame.style.cssText = 'position:absolute;width:0;height:0;border:0;visibility:hidden;';
      document.body.appendChild(frame);
    }
    frame.src = url;
    return true;
  }

  // Files: as the WebAssembly build's imports (fuju_domweb.lib.js), over the core's handles and answers.
  function filePick(request, kind, multiple, startIn, options, accept) {
    core.fileRequests.add(request);
    const refused = () => {
      console.warn('A file picker opens only while the page handles a click or a key press; this one was asked for at another time.');
      core.fileResult(request, 1);
    };
    if (navigator.userActivation && !navigator.userActivation.isActive) {
      refused();
      return;
    }
    const features = pickerFeatures();
    const picker = kind === 0 ? (features & 1) && globalThis.showOpenFilePicker
      : kind === 1 ? (features & 2) && globalThis.showSaveFilePicker : (features & 4) && globalThis.showDirectoryPicker;
    if (typeof picker === 'function') {
      let shown;
      try {
        const o = JSON.parse(options);
        const start = startIn ? core.files.get(startIn) : null;
        if (start && start.kind) o.startIn = start;
        shown = picker.call(globalThis, o);
      } catch (e) {
        shown = Promise.reject(e);
      }
      shown.then(
        (chosen) => core.fileItems(request, Array.isArray(chosen) ? chosen : [chosen]),
        (e) => {
          if (e && e.name === 'AbortError') core.fileResult(request, 1);
          else if (e && e.name === 'SecurityError') refused();
          else core.fileError(request, e);
        });
      return;
    }
    if (kind !== 0) {
      core.fileResult(request, 1);
      return;
    }
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = multiple !== 0;
    if (accept) input.accept = accept;
    input.tabIndex = -1;
    input.setAttribute('aria-hidden', 'true');
    input.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;opacity:0;pointer-events:none;';
    let answered = false;
    const answer = (files) => {
      if (answered) return;
      answered = true;
      input.remove();
      if (files && files.length > 0) core.fileItems(request, Array.from(files));
      else core.fileResult(request, 1);
    };
    input.addEventListener('change', () => answer(input.files));
    // Firefox driven by Playwright reports a cancel before the change that brings the files; a cancel the user makes is
    // never followed by one, and waits this long (ours) for nothing.
    input.addEventListener('cancel', () => setTimeout(() => answer(null), 500));
    document.body.appendChild(input);
    input.click();
  }

  // A chunk the application asked for, straight from the file: the page reads no more than that.
  function fileRead(request, id, offset, count) {
    const file = core.files.get(id);
    const fail = (e) => core.fileError(request, e);
    if (!(file instanceof Blob)) {
      core.fileRequests.add(request);
      fail(new DOMException('The file is no longer available.', 'NotFoundError'));
      return;
    }
    file.slice(offset, offset + count).arrayBuffer().then((bytes) => {
      const message = new Uint8Array(8 + bytes.byteLength);
      message[0] = FILE_DATA;
      new DataView(message.buffer).setUint32(4, request, true);
      message.set(new Uint8Array(bytes), 8);
      send(message.buffer);
    }, (e) => {
      core.fileRequests.add(request);
      fail(e);
    });
  }

  function fileWrite(request, id, bytes) {
    const w = core.files.get(id);
    if (!w || !(w.stream || w.parts)) {
      core.fileSettle(request, Promise.reject(new DOMException('The file is closed.', 'InvalidStateError')));
      return;
    }
    if (w.parts) {
      w.parts.push(bytes);
      core.fileSettle(request, Promise.resolve());
      return;
    }
    w.chain = w.chain.then(() => w.stream.write(bytes));
    core.fileSettle(request, w.chain);
  }

  function fileClose(request, id, abort) {
    const w = core.files.get(id);
    core.files.delete(id);
    if (w && w.parts) {
      if (abort) return;
      // A download: offered under its name, and kept so that the application can read back what it saved.
      const blob = new Blob(w.parts, { type: 'application/octet-stream' });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = w.name;
      link.style.display = 'none';
      document.body.appendChild(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 60000);
      if (request) {
        core.fileRequests.add(request);
        core.fileResult(request, 0, () => ({ handle: core.keepFile(blob), number: blob.size }));
      }
      return;
    }
    if (!w || !w.stream) {
      core.fileSettle(request, Promise.resolve());
      return;
    }
    if (abort) {
      w.chain.then(() => w.stream.abort()).catch(() => {});
      core.fileSettle(request, Promise.resolve());
      return;
    }
    core.fileSettle(request, w.chain.then(() => w.stream.close(), (e) => {
      w.stream.abort().catch(() => {});
      throw e;
    }));
  }

  function services(buffer, kind) {
    const dv = new DataView(buffer);
    const request = dv.getUint32(1, true);
    switch (kind) {
    case CLIPBOARD_WRITE: {
      let text, html = null, at = 6;
      [text, at] = readLong(buffer, at);
      if (dv.getUint8(5)) [html] = readLong(buffer, at);
      clipboardWrite(request, text, html);
      return null;
    }
    case CLIPBOARD_READ:
      clipboardRead(request, dv.getUint8(5));
      return null;
    case CLIPBOARD_FILES:
      if (dv.getUint8(5)) core.readImage(request);
      else core.readPastedFiles(request);
      return null;
    case CLIPBOARD_WRITE_IMAGE:
      core.writeImage(new Uint8Array(buffer, 5)).then((ok) => clipboardAnswer(request, ok ? 2 : 0, ''));
      return null;
    case OPEN_URI:
      uriAnswer(request, core.guard(() => openUri(readLong(buffer, 5)[0])) === true);
      return null;
    case FILE_PICK: {
      const pickKind = dv.getUint8(5), multiple = dv.getUint8(6), startIn = dv.getInt32(7, true);
      const [options, at] = readLong(buffer, 11);
      core.guard(() => filePick(request, pickKind, multiple, startIn, options, readLong(buffer, at)[0]));
      return null;
    }
    case ENABLE_DROP:
      core.enableDrop(request);
      return null;
    case READ_DROP:
      core.readDrop(request, dv.getInt32(5, true));
      return null;
    case DROP_EFFECT: {
      // An answer may arrive after the drop or after the next drag has already entered the surface.
      const w = core.windows.get(request) || core.popups.get(request);
      if (w && w.drag && w.drag.sequence === dv.getInt32(5, true)) w.drag.effect = dv.getUint8(9);
      return null;
    }
    case FILE_CANCEL:
      core.fileRequests.delete(request);
      return null;
    case FILE_OPEN_READ: {
      const id = dv.getInt32(5, true);
      core.fileTask(request, async () => {
        let file = core.files.get(id);
        if (file && file.kind === 'file') {
          await core.permit(file, 'read');
          file = await file.getFile();
        }
        if (!(file instanceof Blob)) throw new DOMException('The file is no longer available.', 'NotFoundError');
        core.fileResult(request, 0, () => ({ handle: core.keepFile(file), number: file.size }));
      });
      return null;
    }
    case FILE_READ:
      fileRead(request, dv.getInt32(5, true), dv.getFloat64(9, true), dv.getInt32(17, true));
      return null;
    case FILE_RELEASE:
      core.files.delete(dv.getInt32(1, true));
      return null;
    case FILE_OPEN_WRITE: {
      const id = dv.getInt32(5, true);
      core.fileTask(request, async () => {
        const handle = core.fileHandle(id, 'file');
        await core.permit(handle, 'readwrite');
        const stream = await handle.createWritable();
        core.fileResult(request, 0, () => ({ handle: core.keepFile({ stream, chain: Promise.resolve() }) }), () => stream.abort().catch(() => {}));
      });
      return null;
    }
    case FILE_WRITE:
      fileWrite(request, dv.getInt32(5, true), new Uint8Array(buffer, 9).slice());
      return null;
    case FILE_CLOSE:
      fileClose(request, dv.getInt32(5, true), dv.getUint8(9) !== 0);
      return null;
    case FOLDER_LIST: {
      const id = dv.getInt32(5, true);
      core.fileTask(request, async () => {
        const folder = core.fileHandle(id, 'directory');
        await core.permit(folder, 'read');
        const entries = [];
        for await (const entry of folder.values()) entries.push(entry);
        core.fileItems(request, entries);
      });
      return null;
    }
    case FOLDER_CREATE_FILE: {
      const id = dv.getInt32(5, true), [name] = readLong(buffer, 9);
      core.fileTask(request, async () => {
        const folder = core.fileHandle(id, 'directory');
        await core.permit(folder, 'readwrite');
        core.fileItems(request, [await folder.getFileHandle(name, { create: true })]);
      });
      return null;
    }
    case DOWNLOAD_OPEN: {
      const [name] = readLong(buffer, 5);
      core.fileRequests.add(request);
      core.fileResult(request, 0, () => ({ handle: core.keepFile({ name: name || 'download', parts: [] }) }));
      return null;
    }
    default:
      throw new Error('A message of an unknown kind: ' + kind);
    }
  }

  // ==== End of the page's services ====

  // ---- The connection ----

  function end(reason) {
    if (ended) return;
    ended = true;
    window.removeEventListener('languagechange', languageChanged);
    for (const query of appearanceQueries) query.removeEventListener?.('change', appearanceChanged);
    for (const id of Array.from(core.popups.keys())) core.guard(() => core.destroyPopup(id));
    for (const id of Array.from(core.windows.keys())) core.guard(() => core.destroyWindow(id));
    host.removeAttribute('data-fuju-loading');
    host.setAttribute('data-fuju-exited', '');
    const box = host.querySelector('.fuju-exited');
    if (box) box.textContent = (reason || 'The connection to the application ended.') + '\nReload the page to connect again.';
    host.dispatchEvent(new CustomEvent('fuju:exit', { bubbles: true, detail: { code: 0, message: reason || '' } }));
    if (socket && socket.readyState === WebSocket.OPEN) socket.close(1000);
  }

  function withLocale(kind, header) {
    const text = core.locale();
    const dv = new DataView(new ArrayBuffer(header + 2 * text.length));
    dv.setUint8(0, kind);
    for (let i = 0; i < text.length; ++i) dv.setUint16(header + 2 * i, text.charCodeAt(i), true);
    return dv;
  }

  function languageChanged() {
    send(withLocale(LOCALE, 1).buffer);
  }

  // Fuju.rs also observes changes after the v5 handshake.
  const appearanceQueries = globalThis.matchMedia ? [
    '(prefers-color-scheme: dark)', '(prefers-contrast: more)',
    '(forced-colors: active)', '(prefers-reduced-motion: reduce)'
  ].map(q => matchMedia(q)) : [];

  function appearanceChanged() {
    for (const id of core.windows.keys()) sendCallback(core.APPEARANCE, [id, appearance(0)], []);
  }

  function appearance(flags) {
    const q = (query) => globalThis.matchMedia && matchMedia(query).matches;
    if (q('(prefers-color-scheme: dark)')) flags |= 16;
    if (q('(prefers-contrast: more)') || q('(forced-colors: active)')) flags |= 32;
    if (q('(prefers-reduced-motion: reduce)')) flags |= 64;
    return flags;
  }

  function hello(flags) {
    flags = appearance(flags) | ACCEPT_A11Y_PATCH | ACCEPT_FADE_CLIP;
    const rect = host.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const dv = withLocale(HELLO, 1 + 2 + 4 + 5 * 8);
    dv.setUint16(1, VERSION, true);
    dv.setUint32(3, flags, true);
    dv.setFloat64(7, rect.width, true);
    dv.setFloat64(15, rect.height, true);
    dv.setFloat64(23, Math.round(rect.width * dpr), true);
    dv.setFloat64(31, Math.round(rect.height * dpr), true);
    dv.setFloat64(39, dpr, true);
    return dv.buffer;
  }

  // The first frame is reported once it has been applied, not when the page asks for it.
  core.firstFrameReported = true;
  const flags = core.start();
  socket = host.fujuSocket ?? new WebSocket(new URL('socket?t=' + encodeURIComponent(token), location.href).href.replace(/^http/, 'ws'));
  socket.binaryType = 'arraybuffer';
  let opened = false;
  socket.onopen = () => {
    opened = true;
    send(hello(flags));
    window.addEventListener('languagechange', languageChanged);
    for (const query of appearanceQueries) query.addEventListener?.('change', appearanceChanged);
    sendFeatures();
    host.dispatchEvent(new CustomEvent('fuju:connected', {
      bubbles: true, detail: { send: postApplication },
    }));
  };
  if (socket.readyState === WebSocket.OPEN) socket.onopen();
  socket.onmessage = (e) => {
    if (!(e.data instanceof ArrayBuffer) || ended) return;
    queue.push(e.data);
    if (!pumping) pump();
  };
  socket.onclose = (e) => {
    const lost = opened && !ended; // Closed without the application's Bye: the network, or the application stopped.
    end(e.reason || null);
    if (lost) watchForApplication();
  };

  // While the application runs, the same address (its token included) answers again once the network is back: the page
  // then loads afresh and opens a new window. The token is made anew each time the application starts, so a restarted
  // application answers this address with a refusal, and the page says to open the address it printed.
  function watchForApplication() {
    const box = host.querySelector('.fuju-exited');
    if (box) box.textContent = 'The connection to the application was lost. Reconnecting…';
    const retry = () => fetch(location.href, { cache: 'no-store' }).then((response) => {
      if (response.ok) location.reload();
      else if (box) box.textContent = 'The application was started again: open the address it printed.';
    }, () => setTimeout(retry, 2000));
    setTimeout(retry, 1000);
  }
})();
