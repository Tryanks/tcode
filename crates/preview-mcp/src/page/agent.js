// Tcode's page agent: installed at document start in the top frame, in a
// script world of Tcode's own where the engine has one. `post` sends one
// string to Tcode; `config` is { nonce, hooksEvent }; `hooks`, where the
// agent shares the page's world, captures the console.
//
// Every message carries the page's nonce and this document's id. Tcode calls
// `globalThis.__tcodePage.call(id, method, args)`; each call is answered once
// with a `reply` message, whenever its promise settles.
(function (post, config, hooks) {
  "use strict";
  if (window !== window.top) return;
  const NAME = "__tcodePage";
  if (Object.prototype.hasOwnProperty.call(globalThis, NAME)) return;

  const stringify = JSON.stringify;
  const doc = Math.random().toString(36).slice(2) + Date.now().toString(36);
  const send = (message) => {
    message.n = config.nonce;
    message.doc = doc;
    try {
      post(stringify(message));
    } catch (_) {}
  };
  // Console entries the page-world hooks see.
  const relay = (entry) => {
    if (!entry || entry.t !== "console") return;
    const message = { t: "console", level: String(entry.level), text: String(entry.text) };
    if (entry.location != null) message.location = String(entry.location);
    send(message);
  };
  if (hooks) {
    hooks(relay);
  } else if (config.hooksEvent) {
    window.addEventListener(config.hooksEvent, (event) => {
      try {
        relay(JSON.parse(event.detail));
      } catch (_) {}
    });
  }

  // The user's own input in the page: what the agent last read may no
  // longer be what is there. Synthetic events (the agent's) are untrusted.
  let generation = 0;
  let snapshotGeneration = 0;
  let reported = false;
  const userActed = (event) => {
    if (!event.isTrusted) return;
    generation += 1;
    if (!reported) {
      reported = true;
      send({ t: "input", generation });
    }
  };
  for (const type of ["pointerdown", "keydown", "paste", "drop", "touchstart"]) {
    window.addEventListener(type, userActed, { capture: true, passive: true });
  }

  // Same-document URL changes (history API, fragments), which no new
  // document announces.
  let href = location.href;
  const checkUrl = () => {
    if (location.href !== href) {
      href = location.href;
      send({ t: "url", url: href });
    }
  };
  window.addEventListener("popstate", checkUrl, true);
  window.addEventListener("hashchange", checkUrl, true);
  const watchUrl = () => new MutationObserver(checkUrl).observe(document, { childList: true, subtree: true });
  if (document.documentElement) watchUrl();
  else document.addEventListener("readystatechange", watchUrl, { once: true });

  const parsed = () =>
    document.readyState !== "loading"
      ? Promise.resolve()
      : new Promise((resolve) => document.addEventListener("DOMContentLoaded", resolve, { once: true }));

  // Refs: one per element for the life of the document.
  const hold = typeof WeakRef === "function" ? (el) => new WeakRef(el) : (el) => ({ deref: () => el });
  const refs = new Map();
  const ids = new WeakMap();
  let nextRef = 0;
  const refOf = (el) => {
    let ref = ids.get(el);
    if (!ref) {
      nextRef += 1;
      ref = "e" + nextRef;
      ids.set(el, ref);
      refs.set(ref, hold(el));
    }
    return ref;
  };

  const resolve = (args, reading) => {
    if (args.ref) {
      const ref = String(args.ref).replace(/^@/, "");
      const held = refs.get(ref);
      const el = held && held.deref();
      if (!el || !el.isConnected) {
        throw new Error(
          "ref " + ref + " is not on the page any more (the page navigated or re-rendered since your snapshot); take a new snapshot"
        );
      }
      if (!reading && generation !== snapshotGeneration) {
        throw new Error("the user acted on the page since your snapshot; take a new snapshot before using its refs");
      }
      return el;
    }
    if (args.selector) {
      let el;
      try {
        el = document.querySelector(args.selector);
      } catch (error) {
        throw new Error("invalid selector: " + error.message);
      }
      if (!el) throw new Error("no element matches selector");
      return el;
    }
    throw new Error("give a ref from preview_snapshot or a CSS selector");
  };

  // --- The accessibility outline -------------------------------------------

  const SKIPPED = new Set(["script", "style", "noscript", "template", "head", "meta", "link", "title", "base"]);
  const INPUT_ROLES = {
    button: "button", submit: "button", reset: "button", image: "button", file: "button", color: "button",
    checkbox: "checkbox", radio: "radio", range: "slider", number: "spinbutton", search: "searchbox",
  };
  const LEAVES = new Set([
    "button", "link", "heading", "img", "textbox", "searchbox", "checkbox", "radio", "switch", "slider",
    "spinbutton", "combobox", "option", "menuitem", "menuitemcheckbox", "menuitemradio", "tab", "progressbar",
    "meter", "separator",
  ]);
  const NAMED_BY_CONTENT = new Set([
    "button", "link", "heading", "option", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "treeitem",
    "cell", "columnheader", "rowheader", "checkbox", "radio", "switch", "tooltip", "generic",
  ]);
  const collapse = (text) => String(text || "").replace(/\s+/g, " ").trim();
  const cut = (text, limit) => {
    if (text.length <= limit) return text;
    const head = text.slice(0, limit).replace(/[\uD800-\uDBFF]$/, "");
    return head + "…(+" + (text.length - head.length) + " chars)";
  };
  const HREF = 100;
  const VALUE = 200;
  const shortHref = (href) => (/^(data|javascript):/i.test(href) ? "" : cut(href, HREF));
  const shortValue = (value) => cut(value, /^data:/i.test(value) ? 24 : VALUE);
  const textOf = (el) => {
    const text = collapse(el.innerText != null ? el.innerText : el.textContent);
    if (text) return text;
    const image = el.querySelector && el.querySelector("img[alt],svg title");
    return image ? collapse(image.getAttribute("alt") || image.textContent) : "";
  };
  const inSection = (el) => !!(el.parentElement && el.parentElement.closest("article,aside,main,nav,section"));

  const roleOf = (el, style) => {
    const explicit = (el.getAttribute("role") || "").trim().split(/\s+/)[0];
    if (explicit === "presentation" || explicit === "none") return null;
    if (explicit && explicit !== "generic") return explicit;
    const tag = el.localName;
    switch (tag) {
      case "a":
      case "area":
        return el.hasAttribute("href") ? "link" : null;
      case "button":
      case "summary":
        return "button";
      case "input": {
        const type = (el.getAttribute("type") || "text").toLowerCase();
        if (type === "hidden") return null;
        return INPUT_ROLES[type] || (el.hasAttribute("list") ? "combobox" : "textbox");
      }
      case "textarea":
        return "textbox";
      case "select":
        return el.multiple || el.size > 1 ? "listbox" : "combobox";
      case "option":
        return "option";
      case "img":
        return el.getAttribute("alt") === "" ? null : "img";
      case "h1": case "h2": case "h3": case "h4": case "h5": case "h6":
        return "heading";
      case "ul": case "ol": case "menu":
        return "list";
      case "li":
        return "listitem";
      case "nav":
        return "navigation";
      case "main":
        return "main";
      case "header":
        return inSection(el) ? null : "banner";
      case "footer":
        return inSection(el) ? null : "contentinfo";
      case "aside":
        return "complementary";
      case "form":
        return "form";
      case "section":
        return el.hasAttribute("aria-label") || el.hasAttribute("aria-labelledby") ? "region" : null;
      case "article":
        return "article";
      case "dialog":
        return "dialog";
      case "table":
        return "table";
      case "tr":
        return "row";
      case "td":
        return "cell";
      case "th":
        return "columnheader";
      case "fieldset":
      case "details":
        return "group";
      case "progress":
        return "progressbar";
      case "meter":
        return "meter";
      case "hr":
        return "separator";
      case "iframe":
        return "iframe";
    }
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return "textbox";
    if (el.hasAttribute("tabindex") && el.tabIndex >= 0) return "generic";
    if (el.hasAttribute("onclick")) return "generic";
    if (style.cursor === "pointer" && el.parentElement && getComputedStyle(el.parentElement).cursor !== "pointer") {
      return "generic";
    }
    return null;
  };

  const labelOf = (el, role) => {
    const labelledby = el.getAttribute("aria-labelledby");
    if (labelledby) {
      const text = collapse(
        labelledby
          .split(/\s+/)
          .map((id) => {
            const target = el.ownerDocument.getElementById(id);
            return target ? textOf(target) : "";
          })
          .join(" ")
      );
      if (text) return text;
    }
    const label = collapse(el.getAttribute("aria-label"));
    if (label) return label;
    const tag = el.localName;
    if (tag === "input" && /^(button|submit|reset)$/i.test(el.type)) {
      return el.value || (el.type === "submit" ? "Submit" : el.type === "reset" ? "Reset" : "");
    }
    if (el.labels && el.labels.length) {
      const text = collapse(Array.from(el.labels).map(textOf).join(" "));
      if (text) return text;
    }
    if (tag === "img" || tag === "area" || (tag === "input" && el.type === "image")) {
      const alt = collapse(el.getAttribute("alt"));
      if (alt) return alt;
    }
    if (tag === "fieldset") {
      const legend = el.querySelector("legend");
      if (legend) return textOf(legend);
    }
    if (tag === "table" && el.caption) return textOf(el.caption);
    return "";
  };
  const nameOf = (el, role) =>
    labelOf(el, role) ||
    (NAMED_BY_CONTENT.has(role) && textOf(el)) ||
    collapse(el.getAttribute("title") || el.getAttribute("placeholder"));

  const valueOf = (el, role) => {
    const tag = el.localName;
    if (tag === "select") {
      return Array.from(el.selectedOptions || [])
        .map((option) => collapse(option.label || option.textContent))
        .join(", ");
    }
    if (tag === "input" || tag === "textarea") {
      if (/^(checkbox|radio|button|submit|reset|image|file|color)$/i.test(el.type)) return "";
      if (el.type === "password") return el.value ? "•".repeat(Math.min(el.value.length, 12)) : "";
      return el.value;
    }
    if (role === "textbox" && el.isContentEditable) return collapse(el.textContent);
    if (role === "link") return el.getAttribute("href") || "";
    if (role === "slider" || role === "progressbar" || role === "meter" || role === "spinbutton") {
      return el.getAttribute("aria-valuetext") || el.getAttribute("aria-valuenow") || "";
    }
    return "";
  };

  const detailsOf = (el, role) => {
    const details = [];
    if (role === "heading") {
      const level = el.getAttribute("aria-level") || (/^h([1-6])$/.exec(el.localName) || [])[1];
      if (level) details.push("level=" + level);
    }
    const checked = el.getAttribute("aria-checked");
    if (checked != null) details.push(checked === "true" ? "checked" : checked === "mixed" ? "mixed" : "unchecked");
    else if (el.localName === "input" && /^(checkbox|radio)$/i.test(el.type)) details.push(el.checked ? "checked" : "unchecked");
    const expanded = el.getAttribute("aria-expanded");
    if (expanded != null) details.push(expanded === "true" ? "expanded" : "collapsed");
    else if (el.localName === "details") details.push(el.open ? "expanded" : "collapsed");
    if (el.getAttribute("aria-selected") === "true" || (el.localName === "option" && el.selected)) details.push("selected");
    if (el.disabled || el.getAttribute("aria-disabled") === "true") details.push("disabled");
    if (el.required || el.getAttribute("aria-required") === "true") details.push("required");
    if (el.readOnly || el.getAttribute("aria-readonly") === "true") details.push("readonly");
    if (el === el.ownerDocument.activeElement && el !== el.ownerDocument.body) details.push("focused");
    return details;
  };

  const quote = (text) =>
    '"' +
    String(text)
      .replace(/\\/g, "\\\\")
      .replace(/"/g, '\\"')
      .replace(/\n/g, "\\n")
      .replace(/\r/g, "\\r")
      .replace(/\t/g, "\\t") +
    '"';

  const ACTIONABLE = new Set([
    "button", "link", "textbox", "searchbox", "checkbox", "radio", "switch", "slider", "spinbutton", "combobox",
    "listbox", "option", "menuitem", "menuitemcheckbox", "menuitemradio", "tab", "treeitem",
  ]);
  const DIALOG_ROLES = new Set(["dialog", "alertdialog"]);
  const PARTS = new Set(["main", "navigation", "region", "form", "table", "iframe"]);
  const STRUCTURE = new Set([
    "main", "navigation", "banner", "contentinfo", "complementary", "region", "search", "dialog", "alertdialog",
    "iframe", "table", "grid", "treegrid", "tree", "menu", "menubar", "tablist", "tabpanel", "toolbar", "listbox",
    "radiogroup", "cell", "gridcell", "columnheader", "rowheader", "progressbar", "meter", "alert", "status",
  ]);
  const REPEATABLE = new Set(["text", "heading", "img"]);

  const clickable = (el, style) =>
    el.hasAttribute("onclick") ||
    (el.hasAttribute("tabindex") && el.tabIndex >= 0) ||
    (style.cursor === "pointer" && !!el.parentElement && getComputedStyle(el.parentElement).cursor !== "pointer");
  const scrollable = (el, style) =>
    el !== document.body &&
    ((/auto|scroll/.test(style.overflowY) && el.scrollHeight > el.clientHeight + 1) ||
      (/auto|scroll/.test(style.overflowX) && el.scrollWidth > el.clientWidth + 1));

  const outline = (root) => {
    const childNodes = (node) => {
      const source = node.shadowRoot || node;
      const out = [];
      for (const child of Array.from(source.childNodes)) {
        if (child.nodeType === 1 && child.localName === "slot" && child.assignedNodes) {
          const assigned = child.assignedNodes({ flatten: true });
          out.push(...(assigned.length ? assigned : Array.from(child.childNodes)));
        } else out.push(child);
      }
      return out;
    };
    const directText = (nodes) => collapse(nodes.filter((node) => node.nodeType === 3).map((node) => node.data).join(" "));

    const box = (el, role, style, name, value, details, children) => {
      let target = ACTIONABLE.has(role) && el.localName !== "option";
      if (!target && role !== "text" && el.localName !== "option") {
        if (role === "generic" || clickable(el, style)) {
          target = true;
          details.push("clickable");
        }
        if (scrollable(el, style)) {
          target = true;
          details.push("scrollable");
        }
      }
      target = target || DIALOG_ROLES.has(role) || (!!name && PARTS.has(role));
      return { el, role, name, value, details, children, target };
    };
    const folded = (node) => {
      if (node.target || node.name || node.value || STRUCTURE.has(node.role) || node.children.length > 1) return [node];
      if (node.details.length && node.role !== "heading") return [node];
      return node.children;
    };
    const repeats = (node, text) =>
      REPEATABLE.has(node.role) && !node.target && !node.value && !node.children.length && text.includes(node.name);

    const visit = (el) => {
      if (SKIPPED.has(el.localName) || el.getAttribute("aria-hidden") === "true") return [];
      const style = getComputedStyle(el);
      if (style.display === "none") return [];
      const invisible = style.visibility === "hidden" || style.visibility === "collapse";
      const role = invisible ? null : roleOf(el, style);
      if (role === "iframe") {
        let inner = null;
        try {
          inner = el.contentDocument;
        } catch (_) {}
        const name = nameOf(el, role) || shortHref(el.getAttribute("src") || "");
        const open = inner && inner.body;
        return [box(el, role, style, name, "", open ? [] : ["cross-origin"], open ? visit(inner.body) : [])];
      }
      if (role && LEAVES.has(role)) {
        const whole = valueOf(el, role);
        const value = el === root ? whole : role === "link" ? shortHref(whole) : shortValue(whole);
        return folded(box(el, role, style, nameOf(el, role), value, detailsOf(el, role), []));
      }
      const nodes = childNodes(el);
      let children = [];
      for (const child of nodes) if (child.nodeType === 1) children.push(...visit(child));
      if (role) {
        const node = box(el, role, style, "", shortValue(valueOf(el, role)), detailsOf(el, role), children);
        node.name = labelOf(el, role);
        if (node.name) {
          node.children = children.filter((child) => child.role !== "text" || child.name !== node.name);
        } else if (!children.length) {
          node.name = nameOf(el, role) || textOf(el);
        } else {
          const content = NAMED_BY_CONTENT.has(role) ? textOf(el) : "";
          const rest = children.filter((child) => !repeats(child, content));
          if (content && (node.target || !rest.length)) {
            node.name = content;
            node.children = rest;
          } else {
            node.name = directText(nodes) || collapse(el.getAttribute("title"));
          }
        }
        node.target = node.target || (!!node.name && PARTS.has(role));
        return folded(node);
      }
      if (invisible || (el.localName === "label" && el.control)) return children;
      const text = children.length ? directText(nodes) : textOf(el);
      if (text) children.unshift({ el, role: "text", name: text, value: "", details: [], children: [], target: false });
      return children;
    };

    const lines = [];
    const flatten = (node, depth) => {
      lines.push({ node, depth });
      for (const child of node.children) flatten(child, depth + 1);
    };
    for (const node of visit(root)) flatten(node, 0);
    return lines;
  };

  const line = ({ node, depth }) => {
    let text = "  ".repeat(depth) + (node.target ? "@" + refOf(node.el) + " " : "") + node.role;
    if (node.name) text += " " + quote(node.name);
    if (node.value && node.value !== node.name) text += " value=" + quote(node.value);
    if (node.details.length) text += " " + node.details.join(" ");
    return text;
  };

  const OUTLINE_BYTES = 25000;
  const page = (lines, from) => {
    const encoder = new TextEncoder();
    const out = [];
    let bytes = 0;
    let at = from;
    for (; at < lines.length; at += 1) {
      let text = line(lines[at]);
      let size = encoder.encode(text).length + 1;
      if (bytes + size > OUTLINE_BYTES) {
        if (out.length) break;
        text = cut(text, OUTLINE_BYTES / 4);
        size = encoder.encode(text).length + 1;
      }
      bytes += size;
      out.push(text);
    }
    return { text: out.join("\n"), next: at };
  };

  const describe = (el) => {
    const role = roleOf(el, getComputedStyle(el)) || el.localName;
    const name = cut(nameOf(el, role), VALUE);
    return name ? { role, name } : { role };
  };
  const reference = (el) => Object.assign({ ref: refOf(el) }, describe(el));

  const QUIET_MS = 150;
  const LONGEST_MS = 1000;
  const EXCERPT = 500;
  const GONE = 200;
  const DIALOGS = 'dialog[open],[role="dialog"],[role="alertdialog"],[aria-modal="true"]';

  const pageLines = () => {
    const boxes = new Map();
    const boxOf = (el) => {
      if (!boxes.has(el)) {
        const style = getComputedStyle(el);
        const inline = (style.display === "inline" || style.display === "contents") && el.parentElement;
        const box = inline ? boxOf(el.parentElement).box : el;
        boxes.set(el, { box, shown: style.visibility === "visible" && box.getClientRects().length > 0 });
      }
      return boxes.get(el);
    };
    const lines = [];
    let last = null;
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const { data, parentElement } = walker.currentNode;
      if (!data.trim() || !parentElement) {
        if (last) lines[lines.length - 1] += " ";
        continue;
      }
      const { box, shown } = boxOf(parentElement);
      if (!shown) continue;
      if (box === last) lines[lines.length - 1] += data;
      else lines.push(data);
      last = box;
    }
    return lines.map(collapse);
  };
  const excerpt = () => cut(pageLines().join("\n"), EXCERPT);
  const openDialogs = () =>
    Array.from(document.querySelectorAll(DIALOGS)).filter(
      (el) =>
        el.getClientRects().length && getComputedStyle(el).visibility !== "hidden" && !el.closest('[aria-hidden="true"]')
    );
  const stateOf = (el) =>
    detailsOf(el, roleOf(el, getComputedStyle(el)))
      .filter((detail) => detail !== "focused")
      .join(" ");

  const fieldValue = (el) =>
    /^(input|textarea|select)$/.test(el.localName) || el.isContentEditable ? valueOf(el, "textbox") : "";

  const watchPage = () => {
    let mutated = false;
    let moved = () => {};
    const observer = new MutationObserver(() => {
      mutated = true;
      moved();
    });
    observer.observe(document, { childList: true, subtree: true, characterData: true, attributes: true });
    return {
      mutated: () => mutated,
      rest: () =>
        new Promise((resolve) => {
          let quiet = null;
          const finish = () => {
            observer.disconnect();
            clearTimeout(quiet);
            clearTimeout(longest);
            resolve();
          };
          const longest = setTimeout(finish, LONGEST_MS);
          moved = () => {
            clearTimeout(quiet);
            quiet = setTimeout(finish, QUIET_MS);
          };
          moved();
        }),
    };
  };

  const acting = async (el, acted, act) => {
    const target = describe(el);
    const before = {
      url: location.href,
      lines: pageLines(),
      dialogs: new Set(openDialogs()),
      focus: activeElement(),
      state: stateOf(el),
      value: fieldValue(el),
    };
    const watching = watchPage();
    act();
    const result = { target };
    checkUrl();
    acted({ target });
    await watching.rest();

    if (el.isConnected && stateOf(el) !== before.state) target.state = stateOf(el);
    if (fieldValue(el) !== before.value) result.value = shortValue(fieldValue(el));
    if (location.href !== before.url) result.url = location.href;
    const dialog = openDialogs().find((el) => !before.dialogs.has(el));
    if (dialog) result.dialog = reference(dialog);
    const focused = activeElement();
    if (focused && focused !== before.focus && focused !== el) result.focus = reference(focused);
    const kept = new Map();
    for (const text of before.lines) kept.set(text, (kept.get(text) || 0) + 1);
    const appeared = pageLines().filter((text) => {
      const count = kept.get(text) || 0;
      if (count) kept.set(text, count - 1);
      return !count;
    });
    const gone = before.lines.filter((text) => {
      const count = kept.get(text) || 0;
      if (count) kept.set(text, count - 1);
      return count;
    });
    if (appeared.length) result.textAppeared = cut(appeared.join("\n"), EXCERPT);
    if (gone.length) result.textGone = cut(gone.join("\n"), GONE);
    if (Object.keys(result).length === 1 && !("state" in target)) {
      result.changed = watching.mutated() ? "no visible text" : "nothing";
    }
    return result;
  };

  // --- Synthetic input -------------------------------------------------------
  // Gap: no engine Tcode drives exposes trusted input to a page script, so
  // these are untrusted DOM events with the default actions done by hand.

  const pointer = (el, type, x, y) => {
    const init = { bubbles: true, cancelable: true, composed: true, view: window, clientX: x, clientY: y, button: 0 };
    const event =
      type.startsWith("pointer") && typeof PointerEvent === "function"
        ? new PointerEvent(type, Object.assign({ pointerId: 1, pointerType: "mouse", isPrimary: true }, init))
        : new MouseEvent(type, init);
    el.dispatchEvent(event);
  };

  const activeElement = () => {
    let el = document.activeElement;
    while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
    return el === document.body ? null : el;
  };

  // A page without the keyboard moves its active element but holds back
  // `blur` and `focus`, which its own listeners wait for.
  const focus = (el, options) => {
    const before = activeElement();
    let told = false;
    const note = () => {
      told = true;
    };
    for (const type of ["blur", "focus"]) window.addEventListener(type, note, true);
    el.focus(options);
    for (const type of ["blur", "focus"]) window.removeEventListener(type, note, true);
    const after = activeElement();
    if (told || after === before) return;
    if (before) before.dispatchEvent(new FocusEvent("blur", { composed: true, relatedTarget: after }));
    if (after) after.dispatchEvent(new FocusEvent("focus", { composed: true, relatedTarget: before }));
  };

  const setValue = (el, value) => {
    const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    const setter = Object.getOwnPropertyDescriptor(proto, "value");
    if (setter && setter.set) setter.set.call(el, value);
    else el.value = value;
  };

  const described = (answer) => (generation ? Object.assign(answer, { generation }) : answer);

  const methods = {
    status: () => described({ url: location.href, title: document.title, loading: document.readyState !== "complete" }),

    snapshot: (args) => {
      const part = args.ref || args.selector;
      const lines = outline(part ? resolve(args, true) : document.body || document.documentElement);
      const from = Math.max(0, Math.trunc(Number(args.from) || 0));
      const shown = page(lines, from);
      snapshotGeneration = generation;
      reported = false;
      const answer = described({ url: location.href, title: document.title });
      if (document.readyState !== "complete") answer.loading = true;
      answer.outline = shown.text;
      if (from >= lines.length && lines.length) answer.note = "the outline has only " + lines.length + " lines";
      else if (part && !lines.length) answer.note = "that element shows nothing";
      else if (shown.next < lines.length) {
        answer.note =
          "lines " + from + "-" + (shown.next - 1) + " of " + lines.length + "; for the rest pass from=" + shown.next +
          ", or a ref or selector for one part";
      }
      return answer;
    },

    click: (args, acted) => {
      const el = resolve(args);
      return acting(el, acted, () => {
        el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
        const rect = el.getBoundingClientRect();
        const x = rect.left + rect.width / 2;
        const y = rect.top + rect.height / 2;
        pointer(el, "pointerdown", x, y);
        pointer(el, "mousedown", x, y);
        if (typeof el.focus === "function") focus(el, { preventScroll: true });
        pointer(el, "pointerup", x, y);
        pointer(el, "mouseup", x, y);
        if (typeof el.click === "function") el.click();
        else pointer(el, "click", x, y);
      });
    },

    type: async (args, acted) => {
      const el = resolve(args);
      const text = String(args.text == null ? "" : args.text);
      const field = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement;
      if (!field && !el.isContentEditable) throw new Error("element is not editable");
      const result = await acting(el, acted, () => {
        focus(el);
        if (field) setValue(el, text);
        else el.textContent = text;
        el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, data: text, inputType: "insertText" }));
        if (field) el.dispatchEvent(new Event("change", { bubbles: true }));
      });
      delete result.changed;
      if ((field ? el.value : el.textContent) === text) delete result.value;
      return result;
    },

    press: (args, acted) => {
      const key = String(args.key);
      const modifiers = args.modifiers || [];
      const target = document.activeElement || document.body;
      if (!target) throw new Error("document has no key target");
      const init = {
        key,
        bubbles: true,
        cancelable: true,
        composed: true,
        altKey: modifiers.includes("Alt"),
        ctrlKey: modifiers.includes("Control"),
        metaKey: modifiers.includes("Meta"),
        shiftKey: modifiers.includes("Shift"),
      };
      return acting(target, acted, () => {
        const proceed = target.dispatchEvent(new KeyboardEvent("keydown", init));
        if (proceed && Array.from(key).length === 1 && !init.ctrlKey && !init.metaKey) {
          if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) {
            const start = target.selectionStart == null ? target.value.length : target.selectionStart;
            const end = target.selectionEnd == null ? start : target.selectionEnd;
            setValue(target, target.value.slice(0, start) + key + target.value.slice(end));
            try {
              target.setSelectionRange(start + key.length, start + key.length);
            } catch (_) {}
            target.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, data: key, inputType: "insertText" }));
          } else if (target.isContentEditable) {
            const selection = getSelection();
            let range = selection && selection.rangeCount ? selection.getRangeAt(0) : null;
            if (!range || !target.contains(range.commonAncestorContainer)) {
              range = document.createRange();
              range.selectNodeContents(target);
              range.collapse(false);
            }
            range.deleteContents();
            const node = document.createTextNode(key);
            range.insertNode(node);
            range.setStartAfter(node);
            range.collapse(true);
            if (selection) {
              selection.removeAllRanges();
              selection.addRange(range);
            }
            target.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, data: key, inputType: "insertText" }));
          }
        }
        if (proceed && key === "Enter" && target instanceof HTMLInputElement) {
          const form = target.closest("form");
          if (form && typeof form.requestSubmit === "function") form.requestSubmit();
        }
        target.dispatchEvent(new KeyboardEvent("keyup", init));
      });
    },

    scroll: (args) => {
      const left = Number(args.deltaX) || 0;
      const top = Number(args.deltaY) || 0;
      if (args.ref || args.selector) {
        const el = resolve(args);
        el.scrollBy({ left, top, behavior: "instant" });
        return { scrollLeft: el.scrollLeft, scrollTop: el.scrollTop, target: describe(el) };
      }
      window.scrollBy({ left, top, behavior: "instant" });
      return { x: window.scrollX, y: window.scrollY };
    },

    // An element's box in the viewport, for a picture of it: scrolled into
    // view first when it is not wholly in view.
    rect: (args) => {
      const el = resolve(args);
      let box = el.getBoundingClientRect();
      if (box.top < 0 || box.left < 0 || box.bottom > innerHeight || box.right > innerWidth) {
        el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
        box = el.getBoundingClientRect();
      }
      return {
        x: box.left,
        y: box.top,
        width: box.width,
        height: box.height,
        scrollX: window.scrollX,
        scrollY: window.scrollY,
        dpr: window.devicePixelRatio || 1,
        viewportWidth: innerWidth,
        viewportHeight: innerHeight,
        target: describe(el),
      };
    },

    wait: (args) =>
      new Promise((done) => {
        const unmet = () => {
          const pending = [];
          if (args.selector != null) {
            let found = null;
            try {
              found = document.querySelector(args.selector);
            } catch (_) {}
            if (!found) pending.push("selector");
          }
          if (args.text != null) {
            const body = document.body;
            const text = body ? body.innerText || body.textContent || "" : "";
            if (!text.includes(args.text)) pending.push("text");
          }
          return pending;
        };
        let observer = null;
        let timer = null;
        const settle = (pending) => {
          if (observer) observer.disconnect();
          if (timer) clearTimeout(timer);
          done({ pending, text: pending.length || args.last ? excerpt() : null });
        };
        const now = unmet();
        if (!now.length || args.last) return settle(now);
        observer = new MutationObserver(() => {
          const pending = unmet();
          if (!pending.length) settle(pending);
        });
        observer.observe(document, { childList: true, subtree: true, characterData: true, attributes: true });
        timer = setTimeout(() => settle(unmet()), Math.max(0, Number(args.timeoutMs) || 0));
      }),

    arrived: async (args) => {
      await watchPage().rest();
      const answer = { url: location.href, title: document.title };
      if (document.readyState !== "complete") answer.loading = true;
      if (args.text) answer.text = excerpt();
      return answer;
    },

    settled: (args) =>
      new Promise((done, fail) => {
        window.addEventListener(
          args.event,
          (event) => {
            const outcome = JSON.parse(event.detail);
            if ("error" in outcome) fail(new Error(outcome.error));
            else done(outcome.value);
          },
          { once: true }
        );
        window.dispatchEvent(new CustomEvent(args.event + "?"));
      }),
  };
  // Whether a method reads or acts on the document, so waits for it to be
  // parsed: the agent is ready at document start.
  const OF_DOCUMENT = new Set(["snapshot", "click", "type", "press", "scroll", "wait", "rect", "arrived"]);

  const reply = (id, ok, payload) => send(ok ? { t: "reply", id, ok: true, value: payload } : { t: "reply", id, ok: false, error: payload });
  const call = (id, method, args) => {
    const run = Object.prototype.hasOwnProperty.call(methods, method) ? methods[method] : null;
    if (!run) return reply(id, false, "unknown page agent method " + method);
    (OF_DOCUMENT.has(method) ? parsed() : Promise.resolve())
      .then(() => run(args || {}, (value) => send({ t: "acted", id, value })))
      .then(
        (value) => reply(id, true, value === undefined ? null : value),
        (error) => reply(id, false, String((error && error.message) || error))
      );
  };

  Object.defineProperty(globalThis, NAME, {
    value: Object.freeze({ call }),
    enumerable: false,
    writable: false,
    configurable: false,
  });
  send({ t: "ready", url: location.href });
})
