"use strict";
// Shared helpers for every page: DOM patching, saving, the rating plate, icons.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();

const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const newId = () => Date.now().toString(16) + Math.random().toString(16).slice(2, 8);
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
// Whole numbers only: the backend rejects fractions, and one bad field would fail every save.
const clampInt = (v, lo, hi) => Math.min(hi, Math.max(lo, Math.round(Number(v) || 0)));

// Click handlers by data-act, and input/change handlers by data-field, filled in by each page script.
const handlers = {};
const inputFields = {};
const changeFields = {};

const icons = {
  home: '<svg viewBox="0 0 24 24"><path d="M3 10 12 3l9 7v9a2 2 0 0 1-2 2h-5v-7h-4v7H5a2 2 0 0 1-2-2z"/></svg>',
  gear: '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3.25"/><path d="m9.8 2-.6 2.5-2 .9L5 4.2 2.6 8.3l1.9 1.9v3.6l-1.9 1.9L5 19.8l2.2-1.2 2 .9.6 2.5h4.4l.6-2.5 2-.9 2.2 1.2 2.4-4.1-1.9-1.9v-3.6l1.9-1.9L19 4.2l-2.2 1.2-2-.9-.6-2.5z"/></svg>',
  layers: '<svg viewBox="0 0 24 24"><path d="m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5"/></svg>',
  headset: '<svg viewBox="0 0 24 24"><path d="M3 16v-4a9 9 0 0 1 18 0v4M4 13h3v7H5a2 2 0 0 1-2-2v-3a2 2 0 0 1 1-2zm16 0h-3v7h2a2 2 0 0 0 2-2v-3a2 2 0 0 0-1-2z"/></svg>',
  mic: '<svg viewBox="0 0 24 24"><rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v4M9 22h6"/></svg>',
  equalizer: '<svg viewBox="0 0 24 24"><path d="M3 10v4M7.5 5v14M12 8v8M16.5 3v18M21 10v4"/></svg>',
  bolt: '<svg viewBox="0 0 24 24"><path d="m14 2-10 12h7l-1 8 10-12h-7z"/></svg>',
  chevron: '<svg viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"/></svg>',
  next: '<svg viewBox="0 0 24 24"><path d="m9 6 6 6-6 6"/></svg>',
  undo: '<svg viewBox="0 0 24 24"><path d="m8 4-5 5 5 5M3 9h12a5.5 5.5 0 0 1 0 11h-3"/></svg>',
  redo: '<svg viewBox="0 0 24 24"><path d="m16 4 5 5-5 5M21 9H9a5.5 5.5 0 0 0 0 11h3"/></svg>',
  up: '<svg viewBox="0 0 24 24"><path d="M12 19V5M5 12l7-7 7 7"/></svg>',
  down: '<svg viewBox="0 0 24 24"><path d="M12 5v14M19 12l-7 7-7-7"/></svg>',
  x: '<svg viewBox="0 0 24 24"><path d="M18 6L6 18M6 6l12 12"/></svg>',
  stop: '<svg viewBox="0 0 24 24"><rect x="6" y="6" width="12" height="12" rx="1.5" fill="currentColor" stroke="none"/></svg>',
  clock: '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>',
  mouse: '<svg viewBox="0 0 24 24"><rect x="6" y="3" width="12" height="18" rx="6"/><path d="M12 7v4"/></svg>',
  copy: '<svg viewBox="0 0 24 24"><rect x="9" y="9" width="11" height="11" rx="1.5"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/></svg>',
  trash: '<svg viewBox="0 0 24 24"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12M9 7V4h6v3"/></svg>',
  plus: '<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>',
  play: '<svg viewBox="0 0 24 24"><path d="M7 5l12 7-12 7z" fill="currentColor"/></svg>',
  key: '<svg viewBox="0 0 24 24"><rect x="3" y="6" width="18" height="12" rx="2"/><path d="M7 10h.01M11 10h.01M15 10h.01M8 14h8"/></svg>',
  reset: '<svg viewBox="0 0 24 24"><path d="M4 12a8 8 0 1 0 2.3-5.6M4 4v4h4"/></svg>',
  shield: '<svg viewBox="0 0 24 24"><path d="M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z"/></svg>',
  check: '<svg viewBox="0 0 24 24"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>',
  brush: '<svg viewBox="0 0 24 24"><path d="M14.5 4.5l5 5-8 8-5-5zM6.5 12.5L4 20l7.5-2.5"/></svg>',
  update: '<svg viewBox="0 0 24 24"><path d="M19.8 12A7.8 7.8 0 1 1 17.4 6.4"/><path d="M18.3 2.8V7h-4.2"/></svg>',
  download: '<svg viewBox="0 0 24 24"><path d="M12 4v11M7 10.5l5 5 5-5M5 20h14"/></svg>',
  eraser: '<svg viewBox="0 0 24 24"><path d="M8 20h12M5 15l9-9 5 5-9 9H8z"/></svg>',
};

// ---------- products ----------
// Photos follow the color picked in setup (A is the app config, loaded in app.js).

const PRODUCTS = {
  mouse: { name: "PRO X Superlight", colors: ["white", "black"] },
  headset: { name: "Arctis Nova 5", colors: ["white", "black"] },
  nk65: { name: "NK65", long: "NK65 Milkshake Edition" },
  proxtkl: { name: "PRO X TKL", long: "PRO X TKL LIGHTSPEED" },
};

function productImg(kind, view, colorOverride) {
  if (kind === "keyboard") return `img/keyboard-${colorOverride || A.keyboard?.model || "nk65"}.webp`;
  const color = colorOverride || A[kind]?.color || "white";
  const dark = color === "black" ? "-black" : "";
  if (kind === "mouse") return `img/mouse-${view || "side"}${dark}.webp`;
  return `img/headset${dark}.webp`;
}

function keyboardName(long = false) {
  const p = PRODUCTS[A.keyboard?.model || "nk65"];
  return long ? p.long : p.name;
}

// ---------- DOM patching ----------
// Rendering builds HTML strings, then patches the live DOM in place instead of
// replacing it, so clicks don't flash the page and focus/hover survive.

let patching = false;
function morph(root, html) {
  const tpl = document.createElement("template");
  tpl.innerHTML = html;
  patching = true;
  try {
    patchChildren(root, tpl.content);
  } finally {
    patching = false;
  }
}

// Only for chrome with no editable fields. A form can change underneath
// identical HTML, for example when a hardware action resets a checkbox.
const lastMarkup = new WeakMap();
function morphChrome(root, html) {
  if (lastMarkup.get(root) === html) return;
  morph(root, html);
  lastMarkup.set(root, html);
}

function sameNode(a, b) {
  if (a.nodeType !== b.nodeType || a.nodeName !== b.nodeName) return false;
  return a.nodeType !== 1 || a.getAttribute("data-key") === b.getAttribute("data-key");
}

function patchChildren(parent, next) {
  // Walk both sibling chains in place. Save the next pointers before moving
  // or replacing nodes so a patch never needs a pair of arrays per element.
  let o = parent.firstChild;
  let n = next.firstChild;
  while (o && n) {
    const oldNext = o.nextSibling, newNext = n.nextSibling;
    if (!sameNode(o, n)) parent.replaceChild(n, o);
    else if (o.nodeType !== 1) {
      if (o.nodeValue !== n.nodeValue) o.nodeValue = n.nodeValue;
    } else {
      patchAttrs(o, n);
      if (o.firstChild || n.firstChild) patchChildren(o, n);
    }
    o = oldNext;
    n = newNext;
  }
  while (n) {
    const sibling = n.nextSibling;
    parent.appendChild(n);
    n = sibling;
  }
  while (o) {
    const sibling = o.nextSibling;
    o.remove();
    o = sibling;
  }
}

function patchAttrs(o, n) {
  for (let i = o.attributes.length - 1; i >= 0; --i) {
    const name = o.attributes[i].name;
    if (!n.hasAttribute(name)) o.removeAttribute(name);
  }
  for (let i = 0; i < n.attributes.length; ++i) {
    const { name, value } = n.attributes[i];
    if (o.getAttribute(name) !== value) o.setAttribute(name, value);
  }
  // A tray action can change the focused switch or slider. Preserve typing only.
  if (o.tagName === "INPUT") {
    if (o.type === "checkbox") o.checked = n.hasAttribute("checked");
    else if (o.type === "range" || o !== document.activeElement) o.value = n.getAttribute("value") ?? "";
  } else if (o.tagName === "OPTION") {
    o.selected = n.hasAttribute("selected");
  }
}

// ---------- saving ----------
// Each device saves its whole config, debounced. `unsaved()` guards incoming
// state events from wiping edits the backend doesn't have yet.

function makeSaver(command, getConfig, onSaved = () => {}) {
  let timer = null;
  let inFlight = null;
  let failed = false;
  const saver = {
    save(delay = 250) {
      clearTimeout(timer);
      timer = setTimeout(saver.flush, delay);
    },
    unsaved: () => timer !== null || !!inFlight || failed,
    async flush() {
      // Only one writer per device. A switch or export also waits for a write
      // started by the timer, including any edits queued while it was running.
      if (inFlight) return inFlight;
      if (timer === null && !failed) return true;
      const write = async () => {
        do {
          clearTimeout(timer);
          timer = null;
          try {
            onSaved(await invoke(command, { config: getConfig() }));
            failed = false;
          } catch (err) {
            failed = true;
            toast(`Couldn't save: ${err}`);
          }
        } while (timer !== null);
        return !failed;
      };
      inFlight = write();
      try {
        return await inFlight;
      } finally {
        inFlight = null;
        render();
      }
    },
  };
  return saver;
}

// Scope history to a single editable value. Never restore a whole device
// configuration over a newer hotkey, tray switch or hardware report.
function editHistory(snapshot = structuredClone) {
  const entries = new Map();
  return {
    before(id, value, group = "") {
      const h = entries.get(id) || { past: [], future: [] };
      const now = performance.now();
      if (!group || h.group !== group || now - h.time > 600) {
        h.past.push(snapshot(value));
        if (h.past.length > 40) h.past.shift();
      }
      h.future = [];
      h.group = group;
      h.time = now;
      entries.set(id, h);
    },
    take(id, current, redo) {
      const h = entries.get(id);
      const source = redo ? h?.future : h?.past;
      if (!source?.length) return;
      h.group = "";
      (redo ? h.past : h.future).push(snapshot(current));
      return source.pop();
    },
    clear(id) {
      if (id === undefined) entries.clear();
      else entries.delete(id);
    },
    buttons(id, scope) {
      const h = entries.get(id);
      return `<div class="history">
        <button class="tbtn" data-act="${scope}-undo" aria-label="Undo" title="Undo (Ctrl+Z)" ${h?.past.length ? "" : "disabled"}>${icons.undo}</button>
        <button class="tbtn" data-act="${scope}-redo" aria-label="Redo" title="Redo (Ctrl+Shift+Z)" ${h?.future.length ? "" : "disabled"}>${icons.redo}</button>
      </div>`;
    },
  };
}

function toast(text, ms = 2600) {
  const t = $("#toast");
  t.textContent = text;
  t.classList.add("show");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.remove("show"), ms);
}

// Two-step delete: the first click arms the button for 3 seconds.
let confirmDelete = null;
function armDelete(id, onConfirm) {
  if (confirmDelete === id) {
    confirmDelete = null;
    onConfirm();
  } else {
    confirmDelete = id;
    setTimeout(() => {
      if (confirmDelete === id) {
        confirmDelete = null;
        render();
      }
    }, 3000);
  }
  render();
}

function focusTitle() {
  const input = $(".pname");
  input?.focus();
  input?.select();
}

// ---------- the rating plate ----------
// A plate is rows of ruled cells: a condensed caption over a value. Cells are
// laid out on a fixed grid so values change in place without reflowing.

// cell(key, caption, valueHtml, { span, cls, meter, low })
// A device's status as a mark: green when connected, yellow while waiting for it, red on a fault.
const statusLevel = (s) => (s.live ? "live" : s.bad ? "bad" : "warn");
const statusMark = (s) => `<span class="${s.live ? "live-mark" : `off-mark ${statusLevel(s)}`}">${s.text}</span>`;

function cell(key, cap, val, o = {}) {
  const cls = ["cell", o.span === 2 ? "span2" : "", o.cellCls || ""].join(" ");
  const meter = o.meter != null ? `<div class="meter ${o.low ? "low" : ""}"><i style="width:${clamp(o.meter, 0, 100)}%"></i></div>` : "";
  return { span: o.span || 1, html: (end) => `<div class="${cls} ${end}" data-cell="${key}"><div class="cap">${cap}</div><div class="val ${o.cls || ""}">${val}</div>${meter}</div>` };
}

// Lay cells onto a grid of `cols` columns, marking the right and bottom edges
// so inner rules are drawn once.
function plate(cells, cols = 4, extra = "") {
  const rows = [];
  let row = [];
  let used = 0;
  for (const c of cells) {
    if (used + c.span > cols) {
      rows.push(row);
      row = [];
      used = 0;
    }
    row.push(c);
    used += c.span;
  }
  if (row.length) rows.push(row);
  const html = rows
    .map((r, ri) => {
      let col = 0;
      return r
        .map((c) => {
          col += c.span;
          const end = [col >= cols ? "r-end" : "", ri === rows.length - 1 ? "b-end" : ""].join(" ");
          return c.html(end);
        })
        .join("");
    })
    .join("");
  return `<div class="plate ${extra}" style="--cols:${cols}">${html}</div>`;
}

const battery = (key, b, charging) =>
  b == null ? cell(key, "Battery", "—", { cls: "dim" }) : cell(key, charging ? "Battery · charging" : "Battery", `${b}<small>%</small>`, { meter: b, low: b <= 15 && !charging });

// Signature: when the hardware reports a change, the changed plate cells flash
// their new value in yellow. Local edits don't flash (they're already seen).
const cellValues = new Map();
let hardwareChange = false;

function flashChangedCells() {
  const flash = hardwareChange;
  hardwareChange = false;
  document.querySelectorAll("[data-cell]").forEach((el) => {
    const id = `${el.closest("[data-key]")?.dataset.key || ""}/${el.dataset.cell}`;
    const v = el.querySelector(".val")?.textContent;
    const before = cellValues.get(id);
    cellValues.set(id, v);
    if (flash && before !== undefined && before !== v) {
      el.classList.add("tick");
      setTimeout(() => el.classList.remove("tick"), 900);
    }
  });
}

// ---------- keys ----------

function codeLabel(code) {
  if (code.startsWith("Key")) return code.slice(3);
  if (code.startsWith("Digit")) return code.slice(5);
  if (code.startsWith("Numpad")) return "Num " + code.slice(6);
  const arrows = { ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→" };
  return arrows[code] || code;
}

function hotkeyHtml(text) {
  const parts = text.split("+").map((p) => `<kbd>${esc(codeLabel(p))}</kbd>`);
  return `<span class="keys">${parts.join('<span class="plus">+</span>')}</span>`;
}

function keysHtml(keys) {
  return `<span class="keys">${keys.map((k) => `<kbd>${esc(k.name)}</kbd>`).join('<span class="plus">+</span>')}</span>`;
}

function slider(field, value, max, disabled = false, label = "", min = 0, step = 1) {
  const pct = ((value - min) / (max - min)) * 100;
  return `<input class="slider" type="range" min="${min}" max="${max}" step="${step}" value="${value}" data-field="${field}" style="--p:${pct}%" aria-label="${esc(label)}" ${disabled ? "disabled" : ""} />`;
}
