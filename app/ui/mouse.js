"use strict";
// Mouse pages: Profiles (DPI, report rate, side buttons, shortcut), Macros, Device.

const RATES = [125, 250, 500, 1000];
const MAX_STAGES = 5;
const MAX_DELAY = 600000; // 10 minutes
const ACTION_TYPES = [
  ["default", "Default"],
  ["disabled", "Disabled"],
  ["keys", "Key combination"],
  ["macro", "Macro"],
  ["dpiShift", "DPI shift (held)"],
  ["dpiCycle", "Cycle DPI stages"],
  ["nextProfile", "Next profile"],
  ["profile", "Switch to profile"],
];
const MODES = [
  ["once", "Once"],
  ["whileHeld", "While held"],
  ["toggle", "Toggle"],
];
const MOUSE_NAMES = { left: "Left click", right: "Right click", middle: "Middle click", back: "Back button", forward: "Forward button" };
const SIDE_NAMES = { back: "Back", forward: "Forward" };

let M = null; // backend state: { config, dpiStage, device, hotkeyErrors, configPath }
const mv = { profileId: null, macroId: null, side: "back" };
let hotkeyCapture = null; // profile, next, kprofile, knext or loadout
let keyCapture = null; // { kind: "back" | "forward" | "step" } while the backend captures keys
let recording = null; // { start, timer, macroId }
let pendingTest = null;

const mcfg = () => M.config;
const profile = () => mcfg().profiles.find((p) => p.id === mv.profileId) || mcfg().profiles[0];
const currentMacro = () => mcfg().macros.find((m) => m.id === mv.macroId);
const clampDpi = (v) => Math.round(Math.min(25600, Math.max(100, Number(v) || 800)) / 50) * 50;

const mouseSaver = makeSaver("mouse_save", mcfg, (st) => {
  M.dpiStage = st.dpiStage;
  M.hotkeyErrors = st.hotkeyErrors;
});

function mouseStatus() {
  const d = M.device;
  if (d.connected) return { text: "Connected", live: true };
  if (d.present) return { text: "Asleep", hint: "Move the mouse to wake it" };
  if (!d.error) return { text: "Searching" };
  return { text: "Not found", hint: "Check the receiver and close G HUB.", bad: true };
}

function statusCell(key, s) {
  return cell(key, "Status", statusMark(s), { cls: "text" });
}

function modeLabel(mode) {
  return (MODES.find((m) => m[0] === mode) || MODES[0])[1];
}

// A short summary of a side-button binding.
function actionSummary(p, side) {
  const a = p[side];
  switch (a.type) {
    case "keys": return a.keys.length ? a.keys.map((k) => k.name).join(" + ") : "No keys set";
    case "macro": return mcfg().macros.find((m) => m.id === a.id)?.name || "No macro chosen";
    case "dpiShift": return `${a.dpi} DPI while held`;
    case "dpiCycle": return "Cycle DPI stages";
    case "nextProfile": return "Next profile";
    case "profile": return `Switch to ${mcfg().profiles.find((q) => q.id === a.id)?.name || "…"}`;
    case "disabled": return "Disabled";
    default: return `${SIDE_NAMES[side]} (default)`;
  }
}

// The status and settings at the top of the mouse page.
function mousePlateCells(p, prefix) {
  const d = M.device;
  const active = mcfg().profiles.find((q) => q.id === mcfg().active) || mcfg().profiles[0];
  const live = d.connected && p.id === active.id;
  const dpi = live && d.dpi ? d.dpi : p.dpiStages[p.dpiIndex];
  const rate = live && d.rate ? d.rate : p.reportRate;
  const dim = live ? "" : "dim";
  return [
    statusCell(`${prefix}status`, mouseStatus()),
    battery(`${prefix}bat`, d.connected ? d.battery : null, d.charging),
    cell(`${prefix}dpi`, live ? "Sensitivity · live" : "Sensitivity", `${dpi}<small>DPI</small>`, { cls: dim }),
    cell(`${prefix}rate`, "Report rate", `${rate}<small>Hz</small>`, { cls: dim }),
  ];
}

function errorsHtml() {
  return (M.hotkeyErrors || []).map((e) => `<div class="error">${esc(e)}</div>`).join("");
}

function hotkeyField(target, value) {
  const listening = hotkeyCapture === target;
  const inner = listening ? "Press a shortcut… (Esc to cancel)" : value ? hotkeyHtml(value) : "Click to set a shortcut";
  const clear = value && !listening ? `<button class="tbtn" data-act="hotkey-clear" data-target="${target}">Clear</button>` : "";
  return `<div class="hotkey-field"><button class="capture ${listening ? "listening" : ""}" data-act="hotkey-set" data-target="${target}">${inner}</button>${clear}</div>`;
}

// ---------- profiles page ----------

// The white PRO X Superlight from above (official product photo), placed over
// the outline the callouts were measured against (symmetric about x = 240).
const MOUSE_IMG = { x: 44, y: 22, w: 392, h: 777 };

function mouseSvg(p, dpi, rate, live) {
  const fixed = (label, value, y, x1, x2, anchor) => `
    <g class="co fixed">
      <text class="co-cap" x="${x1}" y="${y - 14}" text-anchor="${anchor}">${label}</text>
      <line class="co-line" x1="${x1}" y1="${y}" x2="${x2}" y2="${y}" />
      <text class="co-val" x="${x1}" y="${y + 30}" text-anchor="${anchor}">${value}</text>
      <circle class="co-dot" cx="${x2}" cy="${y}" r="6" />
    </g>`;
  const side = (name, y, top, h) => {
    const cls = ["co", "side"];
    if (p[name].type !== "default") cls.push("bound");
    if (mv.side === name) cls.push("sel");
    return `
    <g class="${cls.join(" ")}" data-act="side-pick" data-side="${name}" role="button" aria-label="${SIDE_NAMES[name]} button">
      <rect class="co-hit" x="-300" y="${y - 40}" width="370" height="84" />
      <text class="co-cap" x="-300" y="${y - 14}">${SIDE_NAMES[name].toUpperCase()}</text>
      <line class="co-line" x1="-300" y1="${y}" x2="30" y2="${y}" />
      <text class="co-val" x="-300" y="${y + 30}">${esc(actionSummary(p, name))}</text>
      <rect class="sidebtn" x="32" y="${top}" width="13" height="${h}" rx="3" />
    </g>`;
  };
  const i = MOUSE_IMG;
  return `<svg class="mouse-svg" viewBox="-310 -64 1100 874" role="img" aria-label="PRO X Superlight, top view">
    <defs>
      <filter id="drop" x="-30%" y="-20%" width="160%" height="150%">
        <feDropShadow dx="0" dy="22" stdDeviation="22" flood-color="#000" style="flood-opacity: var(--shadow-a)" />
      </filter>
    </defs>
    <image href="${productImg("mouse", "top")}" x="${i.x}" y="${i.y}" width="${i.w}" height="${i.h}" preserveAspectRatio="xMidYMid meet" filter="url(#drop)" />

    <g class="co fixed">
      <text class="co-cap" x="240" y="-40" text-anchor="middle">MIDDLE CLICK</text>
      <line class="co-line" x1="240" y1="-28" x2="240" y2="150" />
      <circle class="co-dot" cx="240" cy="162" r="6" />
    </g>
    ${fixed("PRIMARY CLICK", "Left click", 210, -300, 150, "start")}
    ${fixed("SECONDARY CLICK", "Right click", 210, 780, 330, "end")}
    ${side("forward", 305, 262, 86)}
    ${side("back", 439, 388, 102)}
    <g class="co fixed">
      <text class="co-cap" x="780" y="560" text-anchor="end">${live ? "LIVE ON MOUSE" : "STORED IN PROFILE"}</text>
      <line class="co-line" x1="780" y1="574" x2="440" y2="574" />
      <text class="m-dpi" x="780" y="626" text-anchor="end">${dpi}</text>
      <text class="m-dpi-sub" x="780" y="652" text-anchor="end">DPI · ${rate} HZ</text>
    </g>
  </svg>`;
}

function profileStrip() {
  const tabs = mcfg().profiles.map((p) => {
    const cls = ["stab"];
    if (p.id === mv.profileId) cls.push("sel");
    if (p.id === mcfg().active) cls.push(M.device.connected ? "live" : "stored");
    const title = p.id === mcfg().active ? ' title="Active profile"' : "";
    return `<button class="${cls.join(" ")}" data-act="profile-open" data-id="${esc(p.id)}"${title}><span class="pdot"></span>${esc(p.name || "Untitled")}</button>`;
  });
  return `<nav class="strip" aria-label="Profiles">${tabs.join("")}<button class="tbtn" data-act="profile-new">${icons.plus}New profile</button></nav>`;
}

function dpiTrack(p) {
  const lo = Math.log(100);
  const span = Math.log(25600) - lo;
  const pos = (v) => (((Math.log(v) - lo) / span) * 100).toFixed(2);
  const knobs = p.dpiStages
    .map((v, i) => `<button class="knob ${i === p.dpiIndex ? "on" : ""}" style="left:${pos(v)}%" data-act="stage-default" data-i="${i}" title="Stage ${i + 1}: ${v} DPI" aria-label="Make stage ${i + 1} the default"></button>`)
    .join("");
  return `<div class="track"><div class="track-line"></div><div class="track-fill" style="width:${pos(p.dpiStages[p.dpiIndex])}%"></div>${knobs}</div>
    <div class="track-scale">${[100, 800, 6400, 25600].map((v) => `<span style="left:${pos(v)}%">${v}</span>`).join("")}</div>`;
}

function stagePlate(p, live) {
  const d = M.device;
  const cells = p.dpiStages.map((v, i) => {
    const cls = ["stage-cell"];
    if (i === p.dpiIndex) cls.push("default");
    if (live && d.dpi === v) cls.push("live");
    const x = p.dpiStages.length > 1 ? `<button class="x" data-act="stage-remove" data-i="${i}" title="Remove stage" aria-label="Remove stage ${i + 1}">${icons.x}</button>` : "";
    return {
      span: 1,
      html: (end) => `<div class="cell ${cls.join(" ")} ${end}" data-act="stage-default" data-i="${i}">
        <div class="cap">Stage ${i + 1}</div>
        <input type="number" min="100" max="25600" step="50" value="${v}" data-field="stage" data-i="${i}" aria-label="Stage ${i + 1} DPI" />${x}</div>`,
    };
  });
  if (p.dpiStages.length < MAX_STAGES) {
    cells.push({ span: 1, html: (end) => `<button class="cell stage-add ${end}" data-act="stage-add" title="Add a stage" aria-label="Add a DPI stage">${icons.plus}</button>` });
  }
  return plate(cells, cells.length, "stages");
}

function profilesPage() {
  const p = profile();
  const d = M.device;
  const isActive = p.id === mcfg().active;
  const live = isActive && d.connected;
  const dpi = (live && d.dpi) || p.dpiStages[p.dpiIndex];
  const rate = (live && d.rate) || p.reportRate;
  const only = mcfg().profiles.length === 1;
  const deleting = confirmDelete === p.id;

  return `<div class="page devpage" data-key="mouse-profiles">
    ${profileStrip()}
    <div class="work">
      <section class="canvas">
        <div class="canvas-head">
          <input class="pname" value="${esc(p.name)}" data-field="profile-name" spellcheck="false" aria-label="Profile name" />
          <div class="pactions">
            ${isActive ? (d.connected ? `<span class="live-mark">Active on mouse</span>` : `<span class="off-mark" title="Applied when the mouse wakes">Active profile</span>`) : `<button class="btn" data-act="activate">Activate</button>`}
            <button class="tbtn" data-act="profile-duplicate">${icons.copy}Duplicate</button>
            <button class="tbtn ${deleting ? "confirm" : "danger"}" data-act="profile-delete" ${only ? "disabled" : ""}>${icons.trash}${deleting ? "Confirm delete" : "Delete"}</button>
          </div>
        </div>
        ${plate(mousePlateCells(p, ""))}
        ${mouseSvg(p, dpi, rate, live)}
      </section>

      <aside class="panel">
        <section class="sec">
          <div class="sec-head"><span class="sec-title">Sensitivity<small>default ${p.dpiStages[p.dpiIndex]} DPI</small></span></div>
          ${dpiTrack(p)}
          ${stagePlate(p, live)}
          <p class="hint">Click a stage to make it this profile's default. A side button can cycle through them.</p>
        </section>

        <section class="sec">
          <div class="sec-head"><span class="sec-title">Report rate</span></div>
          <div class="seg fill" role="radiogroup" aria-label="Report rate">${RATES.map((r) => `<button class="${p.reportRate === r ? "on" : ""}" data-act="rate" data-v="${r}" role="radio" aria-checked="${p.reportRate === r}">${r} Hz</button>`).join("")}</div>
        </section>

        <section class="sec">
          <div class="sec-head">
            <span class="sec-title">Side buttons</span>
            <div class="seg" role="tablist">${["back", "forward"].map((s) => `<button class="${mv.side === s ? "on" : ""}" data-act="side-pick" data-side="${s}" role="tab" aria-selected="${mv.side === s}">${SIDE_NAMES[s]}</button>`).join("")}</div>
          </div>
          ${assignment(p, mv.side)}
        </section>

        <section class="sec">
          <div class="sec-head"><span class="sec-title">Profile shortcut</span></div>
          ${hotkeyField("profile", p.hotkey)}
          ${errorsHtml()}
          <p class="hint">Switch to this profile from anywhere, even in games.</p>
        </section>
      </aside>
    </div>
  </div>`;
}

function assignment(p, side) {
  const a = p[side];
  const name = SIDE_NAMES[side];
  const opts = ACTION_TYPES.map(
    ([v, label]) => `<button class="choice ${a.type === v ? "on" : ""}" data-act="bind-type" data-v="${v}" role="radio" aria-checked="${a.type === v}">${v === "default" ? `Default (${name})` : label}</button>`,
  ).join("");

  let extra;
  switch (a.type) {
    case "keys": {
      const listening = keyCapture && keyCapture.kind === side;
      const inner = listening ? "Press a key combination…" : a.keys.length ? keysHtml(a.keys) : "Click to set keys";
      extra = `<div><button class="capture ${listening ? "listening" : ""}" data-act="keys-capture" data-side="${side}">${inner}</button></div>`;
      break;
    }
    case "macro": {
      if (!mcfg().macros.length) {
        extra = `<span class="muted">No macros yet. <button class="link" data-act="mouse-tab" data-tab="macros">Create one</button></span>`;
      } else {
        const opts = mcfg().macros.map((m) => `<option value="${esc(m.id)}" ${a.id === m.id ? "selected" : ""}>${esc(m.name)}</option>`);
        const missing = !mcfg().macros.some((m) => m.id === a.id) ? `<option value="" selected>Choose a macro…</option>` : "";
        extra = `<select data-field="bind-macro" data-side="${side}" aria-label="Macro">${missing}${opts.join("")}</select>`;
      }
      break;
    }
    case "dpiShift":
      extra = `<div class="inline"><input class="field num" type="number" min="100" max="25600" step="50" value="${a.dpi}" data-field="bind-dpi" data-side="${side}" aria-label="DPI while held" /> DPI while held</div>`;
      break;
    case "profile": {
      const opts = mcfg().profiles.map((q) => `<option value="${esc(q.id)}" ${a.id === q.id ? "selected" : ""}>${esc(q.name)}</option>`);
      extra = `<select data-field="bind-profile" data-side="${side}" aria-label="Profile">${opts.join("")}</select>`;
      break;
    }
    case "dpiCycle":
      extra = `<span class="muted">Steps through this profile's DPI stages.</span>`;
      break;
    case "nextProfile":
      extra = `<span class="muted">Cycles through your profiles in order.</span>`;
      break;
    case "disabled":
      extra = `<span class="muted">The button does nothing.</span>`;
      break;
    default:
      extra = `<span class="muted">Works as ${name.toLowerCase()} in browsers and apps.</span>`;
  }
  return `<div class="choices" role="radiogroup" aria-label="${name} button action">${opts}</div><div class="extra">${extra}</div>`;
}

// ---------- macros page ----------

// Individual steps are immutable. Undo can keep just a copy of their order.
const macroHistory = editHistory((steps) => steps.slice());
let bulkDelay = 50;
const actionCount = (steps) => steps.reduce((n, s) => n + (s.type !== "delay"), 0);
const actionLabel = (n) => `${n} action${n === 1 ? "" : "s"}`;
const macroTime = (ms) => ms < 1000 ? `${ms} ms` : `${+(ms / 1000).toFixed(3)} s`;

// A recording can contain thousands of steps. Keep a few extra rows above and
// below the viewport so arrow keys, Tab and small scrolls retain their targets.
const STEP_HEIGHT = 40;
const MACRO_HEIGHT = 66;
const ROW_BUFFER = 4;
let stepTimes = [];

function indexSteps(steps) {
  if (stepTimes.length !== steps.length + 1) stepTimes = new Float64Array(steps.length + 1);
  for (let i = 0; i < steps.length; i++) {
    stepTimes[i + 1] = stepTimes[i] + (steps[i].type === "delay" ? steps[i].ms : 0);
  }
  return stepTimes[steps.length];
}

function rowRange(count, box, height, reveal = -1) {
  // Before the list is mounted, allow for the title bar and the controls
  // above each list. The extra rows cover small differences between themes.
  const viewport = box?.clientHeight || Math.max(132, window.innerHeight - (height === STEP_HEIGHT ? 320 : 100));
  const visible = Math.ceil(viewport / height) + 1;
  let top = Math.floor((box?.scrollTop || 0) / height);
  if (reveal >= 0) top = clamp(top, reveal - visible + 1, reveal);
  top = clamp(top, 0, Math.max(0, count - visible));
  return [Math.max(0, top - ROW_BUFFER), Math.min(count, top + visible + ROW_BUFFER)];
}

function stepRows(steps, start, end) {
  let rows = "";
  for (let i = start; i < end; i++) rows += stepHtml(steps[i], i, stepTimes[i], i === steps.length - 1);
  return rows;
}

function stepList(m) {
  if (!m.steps.length) return '<div class="empty"><b>No steps yet</b>Record keys and clicks or add a key to begin.</div>';
  const box = $(".meditor")?.dataset.key === m.id ? $(".steps") : null;
  const [first, end] = rowRange(m.steps.length, box, STEP_HEIGHT);
  return `<div class="step-list" style="height:${m.steps.length * STEP_HEIGHT}px;--step-height:${STEP_HEIGHT}px">${stepRows(m.steps, first, end)}</div>`;
}

function scrollRows(list, items, height, rows) {
  if (!list.firstElementChild) return;
  const [first, end] = rowRange(items.length, list.parentElement, height);
  const start = Number(list.firstElementChild.dataset.key);
  const stop = start + list.childElementCount;
  if (first === start && end === stop) return;
  // Keep overlapping DOM rows intact, especially any focused delay input.
  while (list.firstElementChild && +list.firstElementChild.dataset.key < first) list.firstElementChild.remove();
  while (list.lastElementChild && +list.lastElementChild.dataset.key >= end) list.lastElementChild.remove();
  if (first < start) list.insertAdjacentHTML("afterbegin", rows(items, first, Math.min(start, end)));
  if (end > stop) list.insertAdjacentHTML("beforeend", rows(items, Math.max(stop, first), end));
}

function scrollSteps() {
  const list = $(".step-list");
  if (list) scrollRows(list, currentMacro().steps, STEP_HEIGHT, stepRows);
}

function scrollMacros() {
  const list = $(".macro-list");
  if (list) scrollRows(list, mcfg().macros, MACRO_HEIGHT, macroRows);
}

document.addEventListener("scroll", (e) => {
  if (e.target.classList?.contains("steps")) scrollSteps();
  if (e.target.classList?.contains("macro-scroll")) scrollMacros();
}, true);
window.addEventListener("resize", scrollSteps);
window.addEventListener("resize", scrollMacros);

function showStep(i, focus = false) {
  const box = $(".steps");
  if (!box || i < 0 || i >= currentMacro().steps.length) return;
  const top = i * STEP_HEIGHT;
  if (focus || top < box.scrollTop || top + STEP_HEIGHT > box.scrollTop + box.clientHeight) {
    box.scrollTop = top - (box.clientHeight - STEP_HEIGHT) / 2;
    scrollSteps();
  }
  if (focus) box.querySelector(`[data-key="${i}"]`)?.focus({ preventScroll: true });
}

function jumpToStep() {
  const field = $("#step-jump");
  if (!field?.value) return;
  const n = clampInt(field.value, 1, currentMacro().steps.length);
  field.value = n;
  showStep(n - 1, true);
}

function macroRows(macros, first, end) {
  const locked = recording || keyCapture || pendingTest ? "disabled" : "";
  let html = "";
  for (let i = first; i < end; i++) {
    const m = macros[i];
    html += `<button class="mrow ${m.id === mv.macroId ? "sel" : ""}" data-act="macro-open" data-id="${esc(m.id)}" data-key="${i}"
      style="top:${i * MACRO_HEIGHT}px" aria-pressed="${m.id === mv.macroId}" ${locked}>
      <span class="mname">${esc(m.name || "Untitled")}</span>
      <span class="mmeta">${actionLabel(actionCount(m.steps))} · ${modeLabel(m.mode)}</span>
    </button>`;
  }
  return html;
}

// A search or a new macro can select an item far outside the current list.
// Reveal it once, then let the user scroll independently of the editor.
const shownMacro = new WeakMap();
function revealMacro() {
  const box = $(".macro-scroll");
  if (!box || shownMacro.get(box) === mv.macroId) return;
  const firstOpen = !shownMacro.has(box);
  shownMacro.set(box, mv.macroId);
  const selected = box.querySelector(".mrow.sel");
  if (selected && !(firstOpen && selected.dataset.key === "0")) selected.scrollIntoView({ block: "nearest" });
}

function macrosPage() {
  const macros = mcfg().macros;
  const index = Math.max(0, macros.findIndex(m => m.id === mv.macroId));
  const m = macros[index];
  mv.macroId = m?.id ?? null;
  const locked = recording || keyCapture || pendingTest ? "disabled" : "";
  const box = $(".macro-scroll");
  const reveal = !m || shownMacro.get(box) === mv.macroId ? -1 : index;
  const [first, end] = rowRange(macros.length, box, MACRO_HEIGHT, reveal);
  const editor = m
    ? macroEditor(m)
    : `<div class="empty"><b>No macros yet</b>Record keys and clicks once, then bind the macro to a side button or a keyboard key.<br><button class="btn" data-act="macro-new">${icons.plus}New macro</button></div>`;
  return `<div class="page mpage" data-key="macros">
    <aside class="mlist">
      <div class="list-head"><span class="sec-title">Macros<small>${macros.length}</small></span><button class="tbtn" data-act="macro-new" ${locked}>${icons.plus}New</button></div>
      <div class="macro-scroll"><div class="macro-list" style="height:${macros.length * MACRO_HEIGHT}px;--macro-height:${MACRO_HEIGHT}px">${macroRows(macros, first, end)}</div></div>
    </aside>
    <section class="meditor" data-key="${esc(m?.id)}">${editor}</section>
  </div>`;
}

function macroEditor(m) {
  const deleting = confirmDelete === m.id;
  const usedBy = [];
  for (const p of mcfg().profiles) {
    for (const side of ["back", "forward"]) {
      if (p[side].type === "macro" && p[side].id === m.id) usedBy.push(`${p.name} · ${SIDE_NAMES[side]}`);
    }
  }
  usedBy.push(...keyboardMacroUses(m.id));
  const locked = recording || keyCapture || pendingTest ? "disabled" : "";
  const recBar = recording
    ? `<div class="rec-bar"><span class="rec-dot"></span><span class="rec-time" id="rec-time">${recordingTime()}</span>
        <span class="grow">Recording keys and clicks. Clicks in kit are ignored.</span>
        <button class="tbtn" data-act="rec-discard" ${recording.stopping ? "disabled" : ""}>Discard</button>
        <button class="btn" data-act="rec-stop" ${recording.stopping ? "disabled" : ""}>${icons.stop}Stop</button></div>`
    : "";
  const addKeyListening = keyCapture && keyCapture.kind === "step";
  const hint = m.mode === "once" ? "Plays on each press" : m.mode === "whileHeld" ? "Loops until you release" : "Press again to stop looping";
  const actions = actionCount(m.steps);
  const elapsed = indexSteps(m.steps);

  const playback = {
    span: 2,
    html: (end) => `<div class="cell span2 ${end}"><div class="cap">Playback</div><div class="seg">${MODES.map(([v, l]) => `<button class="${m.mode === v ? "on" : ""}" data-act="macro-mode" data-v="${v}" aria-pressed="${m.mode === v}" ${locked}>${l}</button>`).join("")}</div></div>`,
  };
  const repeat = {
    span: 1,
    html: (end) => `<div class="cell ${end}"><div class="cap">Repeat</div>${m.mode === "once" ? `<div class="inline"><input class="field num" type="number" min="1" max="1000" value="${m.repeat}" data-field="macro-repeat" aria-label="Repeat count" ${locked} /> times</div>` : `<div class="val text">Continuous</div>`}</div>`,
  };

  return `<div class="canvas-head">
      <input class="pname" value="${esc(m.name)}" data-field="macro-name" spellcheck="false" aria-label="Macro name" placeholder="Untitled" ${locked} />
      <div class="pactions">
        ${pendingTest ? `<button class="btn" data-act="macro-test">${icons.stop}Cancel test</button>` :
          `<button class="btn" data-act="macro-test" ${actions ? locked : "disabled"} title="Plays after 2 seconds so you can switch windows">${icons.play}Test</button>`}
        <button class="tbtn" data-act="macro-duplicate" ${locked}>${icons.copy}Duplicate</button>
        <button class="tbtn ${deleting ? "confirm" : "danger"}" data-act="macro-delete" ${locked}>${icons.trash}${deleting ? "Confirm delete" : "Delete"}</button>
      </div>
    </div>
    ${plate([
      playback,
      repeat,
      cell("len", "Delay per pass", macroTime(elapsed)),
      cell("used", "Bound to", usedBy.length ? `<span title="${esc(usedBy.join(", "))}">${esc(usedBy.join(", "))}</span>` : "Unassigned", { span: 2, cls: "text" }),
      cell("hint", "Behavior", hint, { span: 2, cls: "text" }),
    ])}

    <div class="steps-head">
      <span class="sec-title">Steps<small>${actionLabel(actions)}</small></span>
      ${recording || pendingTest ? "" : `<div class="tools">
        ${addKeyListening ? "" : macroHistory.buttons(m.id, "macro")}
        <span class="sep"></span>
        <button class="tbtn rec" data-act="rec-start" ${locked}><span class="rdot"></span>${m.steps.length ? "Re-record" : "Record"}</button>
        <button class="tbtn" data-act="step-add-key" title="${addKeyListening ? "Click again to cancel" : "Capture a key or combination"}">${icons.key}${addKeyListening ? "Press a key…" : "Add key"}</button>
        <button class="tbtn" data-act="step-add-delay" ${locked}>${icons.clock}Add delay</button>
      </div>`}
    </div>
    ${recBar || `<div class="tools delay-tools">
      <label class="inline">Delay between actions <input class="field num" type="number" min="0" max="${MAX_DELAY}" value="${bulkDelay}" id="all-delays" data-field="bulk-delay" ${locked} /> ms</label>
      <button class="tbtn" data-act="delays-set" ${actions > 1 ? locked : "disabled"}>Apply to all</button>
      <button class="tbtn" data-act="delays-clear" ${m.steps.length > actions ? locked : "disabled"}>Remove delays</button>
      ${m.steps.length > 20 ? `<span class="inline jump">
        <label for="step-jump">Step</label>
        <input class="field num" id="step-jump" type="number" min="1" max="${m.steps.length}" placeholder="${m.steps.length}" aria-label="Go to step" title="Go to step (Ctrl+G)" ${locked} />
        <button class="tbtn" data-act="step-jump" ${locked}>Go</button>
      </span>` : ""}
    </div>`}
    <fieldset class="steps" aria-label="Macro steps" ${locked}>${stepList(m)}</fieldset>`;
}

function stepHtml(s, i, elapsed, last) {
  let body;
  const arrow = (down) => `<span class="arrow ${down ? "down" : "up"}" title="${down ? "Press" : "Release"}">${down ? icons.down : icons.up}</span>`;
  if (s.type === "delay") {
    body = `${icons.clock}<span>Wait</span><input class="field num" type="number" min="0" max="${MAX_DELAY}" value="${s.ms}" data-field="step-ms" data-i="${i}" aria-label="Wait in milliseconds" /><span>ms</span>`;
  } else if (s.type === "key") {
    body = `${arrow(s.down)}<kbd>${esc(s.key.name)}</kbd><span class="muted">${s.down ? "press" : "release"}</span>`;
  } else {
    body = `${arrow(s.down)}${icons.mouse}<span>${MOUSE_NAMES[s.button]}</span><span class="muted">${s.down ? "press" : "release"}</span>`;
  }
  return `<div class="step ${s.type}" role="group" tabindex="-1" data-key="${i}" style="top:${i * STEP_HEIGHT}px" aria-label="Step ${i + 1}">
    <span class="step-idx">${i + 1}</span>
    <span class="step-time" title="Elapsed delay before this step">${macroTime(elapsed)}</span>
    <span class="step-kind">${body}</span>
    <div class="step-tools">
      <button data-act="step-up" data-i="${i}" title="Move up" aria-label="Move step up" ${i ? "" : "disabled"}>${icons.up}</button>
      <button data-act="step-down" data-i="${i}" title="Move down" aria-label="Move step down" ${last ? "disabled" : ""}>${icons.down}</button>
      <button class="del" data-act="step-del" data-i="${i}" title="Remove" aria-label="Remove step">${icons.x}</button>
    </div>
  </div>`;
}

// ---------- device page ----------

function mouseDevicePage() {
  const d = M.device;
  const s = mouseStatus();
  return `<div class="page fpage" data-key="mouse-device"><div class="fpage-inner">
    <h1 class="h1">${PRODUCTS.mouse.name}</h1>
    ${plate([
      statusCell("status", s),
      battery("bat", d.connected ? d.battery : null, d.charging),
      cell("dpi", "Current DPI", d.connected && d.dpi ? d.dpi : "—", { cls: d.connected && d.dpi ? "" : "dim" }),
      cell("rate", "Report rate", d.connected && d.rate ? `${d.rate}<small>Hz</small>` : "—", { cls: d.connected && d.rate ? "" : "dim" }),
      cell("name", "Reported as", esc(d.name || "—"), { span: 2, cls: "text" }),
      cell("profile", "Active profile", esc((mcfg().profiles.find((p) => p.id === mcfg().active) || {}).name || "—"), { span: 2, cls: "text" }),
    ])}
    ${s.hint ? `<p class="hint">${s.hint}</p>` : ""}

    <h2 class="h2">Switching</h2>
    <div class="row">
      <div><div class="rtitle">Next-profile shortcut</div><p class="hint">Cycle through every profile with one shortcut.</p></div>
      ${hotkeyField("next", mcfg().settings.nextProfileHotkey)}
    </div>
    ${errorsHtml()}
    <p class="hint">Profiles also switch from the tray menu, each profile's own shortcut, or a side button set to "Next profile" or "Switch to profile". kit re-applies the active profile whenever the mouse wakes. G HUB must stay closed, or the mouse won't answer kit.</p>
  </div></div>`;
}

// ---------- actions ----------

function defaultAction(type) {
  switch (type) {
    case "keys": return { type, keys: [] };
    case "macro": return { type, id: mcfg().macros[0]?.id || "" };
    case "dpiShift": return { type, dpi: 400 };
    case "profile": return { type, id: (mcfg().profiles.find((q) => q.id !== profile().id) || profile()).id };
    default: return { type };
  }
}

async function activateProfile(id) {
  // Send pending edits first, or the state that comes back would drop them.
  if (!(await mouseSaver.flush())) return;
  onMouseState(await invoke("activate_profile", { id }));
  render();
}

async function captureKeys(kind) {
  // Remember what the keys are for: the user may switch tabs while capturing.
  const targetId = kind === "step" ? mv.macroId : profile().id;
  const captured = await captureCombo(kind, (keys) => {
    if (kind === "step") {
      const m = mcfg().macros.find((x) => x.id === targetId);
      if (m) {
        macroHistory.before(m.id, m.steps);
        for (const key of keys) m.steps.push({ type: "key", key, down: true });
        for (const key of [...keys].reverse()) m.steps.push({ type: "key", key, down: false });
      }
    } else {
      const p = mcfg().profiles.find((x) => x.id === targetId);
      if (p) p[kind] = { type: "keys", keys };
    }
    mouseSaver.save(0);
  });
  if (captured && kind === "step" && currentMacro()?.id === targetId) showStep(currentMacro().steps.length - 1);
}

// Let the backend capture one key combination (it also sees keys typed into
// this window), then hand the keys to `onKeys`. Clicking again cancels.
async function captureCombo(kind, onKeys) {
  if (keyCapture) return cancelCombo();
  const session = { kind };
  keyCapture = session;
  render();
  try {
    await invoke("pause_hotkeys");
    if (session.cancelled) return;
    session.listening = true;
    const keys = await invoke("capture_keys");
    if (session.cancelled || !keys?.length) return;
    onKeys(keys);
    return true;
  } catch (err) {
    if (!session.cancelled) toast(`Couldn't capture keys. ${err}`);
  } finally {
    keyCapture = null;
    if (!hotkeyCapture && !kv.listening) invoke("resume_hotkeys").catch(err => toast(String(err)));
    render();
  }
}

function cancelCombo() {
  if (!keyCapture || keyCapture.cancelled) return;
  keyCapture.cancelled = true;
  if (keyCapture.listening) invoke("cancel_capture").catch(err => toast(String(err)));
}

const recordingTime = () => `${((performance.now() - recording.start) / 1000).toFixed(1)}s`;

function startRecording() {
  if (recording || keyCapture || !currentMacro()) return;
  // Lock the editor immediately, even if Stop or navigation beats the reply.
  const session = { start: performance.now(), macroId: mv.macroId };
  recording = session;
  session.started = invoke("start_recording").catch((err) => {
    clearInterval(session.timer);
    recording = null;
    toast(`Couldn't record: ${err}`);
    render();
  });
  session.timer = setInterval(() => {
    const el = $("#rec-time");
    if (el) el.textContent = recordingTime();
  }, 100);
  render();
}

function stopRecording(discard = false) {
  if (!recording || recording.stopping) return recording?.stopping;
  const session = recording;
  session.stopping = finishRecording(session, discard);
  render();
  return session.stopping;
}

function cancelMacroTest() {
  if (!pendingTest) return;
  clearTimeout(pendingTest.timer);
  pendingTest = null;
  toast("Test cancelled");
  render();
}

async function testMacro(el) {
  if (pendingTest) return cancelMacroTest();
  // Blur before playback so an injected Space or Enter can't click Test.
  el.blur();
  const session = { id: currentMacro().id };
  pendingTest = session;
  render();
  const saved = await mouseSaver.flush();
  if (pendingTest !== session) return;
  if (!saved) {
    pendingTest = null;
    render();
    return;
  }
  toast("Playing in 2 seconds…", 2000);
  session.timer = setTimeout(() => {
    if (pendingTest !== session) return;
    pendingTest = null;
    if (currentMacro()?.id === session.id) {
      invoke("test_macro", { id: session.id }).catch(err => toast(String(err)));
    }
    render();
  }, 2000);
}

async function finishRecording(session, discard) {
  await session.started;
  if (recording !== session) return;
  try {
    const steps = await invoke("stop_recording");
    clearInterval(session.timer);
    recording = null;
    const m = mcfg().macros.find((x) => x.id === session.macroId);
    if (discard || !m) toast("Recording discarded");
    else if (!steps?.length || !actionCount(steps)) toast("No actions recorded. Steps unchanged.");
    else {
      replaceSteps(m, steps);
      toast(`Recorded ${actionLabel(actionCount(steps))}`);
    }
  } catch (err) {
    session.stopping = null;
    toast(`Couldn't stop recording: ${err}`);
  }
  render();
}

function replaceSteps(m, steps) {
  if (JSON.stringify(m.steps) === JSON.stringify(steps)) return;
  macroHistory.before(m.id, m.steps);
  m.steps = steps;
  mouseSaver.save(0);
}

function restoreSteps(redo) {
  const m = currentMacro();
  if (!m || recording || keyCapture) return;
  const steps = macroHistory.take(m.id, m.steps, redo);
  if (!steps) return;
  m.steps = steps;
  mouseSaver.save(0);
  render();
}

function moveStep(i, dir) {
  const m = currentMacro();
  const steps = m.steps;
  const j = i + dir;
  if (j < 0 || j >= steps.length) return;
  macroHistory.before(m.id, steps);
  [steps[i], steps[j]] = [steps[j], steps[i]];
  mouseSaver.save(0);
  render();
  showStep(j);
}

function setHotkey(target, value) {
  if (target === "loadout") {
    loadoutShortcut = value;
    setHotkeyCapture(null);
    drawLoadoutShortcut();
    const owner = shortcutConflict(value);
    $("#loadout-error").textContent = owner ? "That shortcut is already used by " + owner + "." : "";
    return;
  }
  const owner = shortcutConflict(value, target);
  if (owner) {
    setHotkeyCapture(null);
    render();
    toast("That shortcut is already used by " + owner + ".");
    return;
  }
  if (target === "kprofile" || target === "knext") {
    if (target === "knext") kcfg().nextProfileHotkey = value;
    else keyProfile().hotkey = value;
    keyboardSaver.save(0);
  } else {
    if (target === "next") mcfg().settings.nextProfileHotkey = value;
    else profile().hotkey = value;
    mouseSaver.save(0);
  }
  setHotkeyCapture(null);
  render();
}

// Global hotkeys are off while capturing, so a combo that is already in use
// reaches this window instead of switching profiles.
function setHotkeyCapture(target) {
  const was = hotkeyCapture;
  hotkeyCapture = target;
  if (!was && target) invoke("pause_hotkeys");
  else if (was && !target) invoke("resume_hotkeys");
  if (was === "loadout" || target === "loadout") drawLoadoutShortcut();
}

Object.assign(handlers, {
  "profile-open"(el) {
    setHotkeyCapture(null);
    mv.profileId = el.dataset.id;
    render();
  },
  "profile-new"() {
    const p = { id: newId(), name: `Profile ${mcfg().profiles.length + 1}`, dpiStages: [400, 800, 1600], dpiIndex: 1, reportRate: 1000, back: { type: "default" }, forward: { type: "default" }, hotkey: null };
    mcfg().profiles.push(p);
    mv.profileId = p.id;
    mouseSaver.save(0);
    render();
    focusTitle();
  },
  "profile-duplicate"() {
    const p = structuredClone(profile());
    p.id = newId();
    p.name = `${p.name} copy`;
    p.hotkey = null;
    mcfg().profiles.splice(mcfg().profiles.indexOf(profile()) + 1, 0, p);
    mv.profileId = p.id;
    mouseSaver.save(0);
    render();
  },
  "profile-delete"() {
    const p = profile();
    armDelete(p.id, () => {
      mcfg().profiles = mcfg().profiles.filter((q) => q.id !== p.id);
      if (mcfg().active === p.id) mcfg().active = mcfg().profiles[0].id;
      for (const q of mcfg().profiles) {
        for (const side of ["back", "forward"]) if (q[side].type === "profile" && q[side].id === p.id) q[side] = { type: "default" };
      }
      mv.profileId = mcfg().profiles[0].id;
      mouseSaver.save(0);
      toast(`Deleted "${p.name}"`);
    });
  },
  activate() {
    activateProfile(profile().id);
  },
  "side-pick"(el) {
    mv.side = el.dataset.side;
    render();
  },
  "bind-type"(el) {
    const p = profile();
    if (p[mv.side].type === el.dataset.v) return;
    p[mv.side] = defaultAction(el.dataset.v);
    mouseSaver.save(0);
    render();
  },
  "stage-default"(el, e) {
    if (e.target.closest("input, .x")) return;
    profile().dpiIndex = Number(el.dataset.i);
    mouseSaver.save(0);
    render();
  },
  "stage-remove"(el) {
    const p = profile();
    const i = Number(el.dataset.i);
    p.dpiStages.splice(i, 1);
    if (p.dpiIndex >= i && p.dpiIndex > 0) p.dpiIndex--;
    mouseSaver.save(0);
    render();
  },
  "stage-add"() {
    const p = profile();
    const last = p.dpiStages[p.dpiStages.length - 1];
    p.dpiStages.push(clampDpi(last * 2));
    mouseSaver.save(0);
    render();
    document.querySelector(`.stage-cell input[data-i="${p.dpiStages.length - 1}"]`)?.select();
  },
  rate(el) {
    profile().reportRate = Number(el.dataset.v);
    mouseSaver.save(0);
    render();
  },
  "keys-capture"(el) {
    captureKeys(el.dataset.side);
  },
  "hotkey-set"(el) {
    stopListening();
    setHotkeyCapture(hotkeyCapture === el.dataset.target ? null : el.dataset.target);
    render();
  },
  "hotkey-clear"(el) {
    setHotkey(el.dataset.target, null);
  },
  "macro-new"() {
    const m = { id: newId(), name: `Macro ${mcfg().macros.length + 1}`, mode: "once", repeat: 1, steps: [] };
    mcfg().macros.push(m);
    mv.macroId = m.id;
    mouseSaver.save(0);
    render();
    focusTitle();
  },
  "macro-open"(el) {
    mv.macroId = el.dataset.id;
    render();
  },
  "macro-duplicate"() {
    const source = currentMacro();
    const m = { ...structuredClone(source), id: newId(), name: `${source.name || "Untitled"} copy` };
    mcfg().macros.splice(mcfg().macros.indexOf(source) + 1, 0, m);
    mv.macroId = m.id;
    mouseSaver.save(0);
    render();
    focusTitle();
  },
  "macro-undo"() {
    restoreSteps(false);
  },
  "macro-redo"() {
    restoreSteps(true);
  },
  "macro-delete"() {
    const m = currentMacro();
    armDelete(m.id, () => {
      macroHistory.clear(m.id);
      mcfg().macros = mcfg().macros.filter((x) => x.id !== m.id);
      for (const p of mcfg().profiles) {
        for (const side of ["back", "forward"]) if (p[side].type === "macro" && p[side].id === m.id) p[side] = { type: "default" };
      }
      mv.macroId = mcfg().macros[0]?.id || null;
      mouseSaver.save(0);
      toast(`Deleted "${m.name}"`);
    });
  },
  "macro-mode"(el) {
    currentMacro().mode = el.dataset.v;
    mouseSaver.save(0);
    render();
  },
  "macro-test": testMacro,
  "rec-start"() {
    startRecording();
  },
  "rec-stop"() {
    return stopRecording();
  },
  "rec-discard"() {
    return stopRecording(true);
  },
  "step-add-key"() {
    captureKeys("step");
  },
  "step-jump": jumpToStep,
  "step-add-delay"() {
    const m = currentMacro();
    macroHistory.before(m.id, m.steps);
    m.steps.push({ type: "delay", ms: bulkDelay });
    mouseSaver.save(0);
    render();
    showStep(m.steps.length - 1);
  },
  "step-up"(el) {
    moveStep(Number(el.dataset.i), -1);
  },
  "step-down"(el) {
    moveStep(Number(el.dataset.i), 1);
  },
  "step-del"(el) {
    const m = currentMacro();
    macroHistory.before(m.id, m.steps);
    m.steps.splice(Number(el.dataset.i), 1);
    mouseSaver.save(0);
    render();
  },
  "delays-set"() {
    const m = currentMacro();
    // Apply exactly one delay between each pair of actions.
    const actions = m.steps.filter((s) => s.type !== "delay");
    replaceSteps(m, actions.flatMap((s, i) => (i && bulkDelay ? [{ type: "delay", ms: bulkDelay }, s] : [s])));
    render();
  },
  "delays-clear"() {
    const m = currentMacro();
    replaceSteps(m, m.steps.filter((s) => s.type !== "delay"));
    render();
  },
});

Object.assign(inputFields, {
  "profile-name"(el) {
    profile().name = el.value;
    mouseSaver.save();
    render();
  },
  "macro-name"(el) {
    currentMacro().name = el.value;
    mouseSaver.save();
    render();
  },
  "step-ms"(el) {
    const m = currentMacro();
    const i = Number(el.dataset.i);
    const step = m.steps[i];
    const ms = clampInt(el.value, 0, MAX_DELAY);
    if (ms === step.ms) return;
    macroHistory.before(m.id, m.steps, `delay-${i}`);
    m.steps[i] = { type: "delay", ms };
    mouseSaver.save();
    // A wait changes only later timestamps and the total. Keep the input
    // untouched while typing, including temporary empty or partial numbers.
    const delta = ms - step.ms;
    for (let j = i + 1; j < stepTimes.length; j++) stepTimes[j] += delta;
    $('.meditor [data-cell="len"] .val').textContent = macroTime(stepTimes[m.steps.length]);
    for (const row of $(".step-list").children) {
      const j = Number(row.dataset.key);
      if (j > i) row.querySelector(".step-time").textContent = macroTime(stepTimes[j]);
    }
    $('[data-act="macro-undo"]').disabled = false;
    $('[data-act="macro-redo"]').disabled = true;
  },
  "bulk-delay"(el) {
    bulkDelay = clampInt(el.value, 0, MAX_DELAY);
  },
  "macro-repeat"(el) {
    currentMacro().repeat = clampInt(el.value, 1, 1000);
    mouseSaver.save();
  },
});

// Numbers that need clamping are committed on change (blur / Enter), not per keystroke.
Object.assign(changeFields, {
  "bulk-delay"(el) {
    el.value = bulkDelay;
  },
  "step-ms"(el) {
    el.value = currentMacro().steps[Number(el.dataset.i)].ms;
  },
  stage(el) {
    const v = clampDpi(el.value);
    el.value = v;
    profile().dpiStages[Number(el.dataset.i)] = v;
    mouseSaver.save(0);
    render();
  },
  "bind-macro"(el) {
    profile()[el.dataset.side].id = el.value;
    mouseSaver.save(0);
    render();
  },
  "bind-profile"(el) {
    profile()[el.dataset.side].id = el.value;
    mouseSaver.save(0);
    render();
  },
  "bind-dpi"(el) {
    const v = clampDpi(el.value);
    el.value = v;
    profile()[el.dataset.side].dpi = v;
    mouseSaver.save(0);
    render();
  },
});

// Windows doesn't run the global keyboard hook for keys typed into our own
// window, so forward them to the recorder ourselves while it is listening.
function forwardKey(e, down) {
  if ((!keyCapture || keyCapture.cancelled) && !recording) return false;
  e.preventDefault();
  if (!e.repeat) invoke("ui_key", { code: e.code, down });
  return true;
}

// Returns true when the key was used for a hotkey capture.
function captureHotkey(e) {
  if (!hotkeyCapture) return false;
  e.preventDefault();
  if (e.key === "Escape") {
    setHotkeyCapture(null);
    render();
    return true;
  }
  const mods = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Super");
  if (/^(Control|Alt|Shift|Meta|OS)(Left|Right)?$/.test(e.code) || ["Control", "Alt", "Shift", "Meta"].includes(e.key)) return true;
  // Some synthetic/remapped keyboards leave `code` empty; fall back to `key`.
  let code = e.code;
  if (!code && /^[a-z]$/i.test(e.key)) code = "Key" + e.key.toUpperCase();
  else if (!code && /^[0-9]$/.test(e.key)) code = "Digit" + e.key;
  if (!code) return true;
  // A bare key would be taken from every app: typing it would switch profiles.
  if (!mods.length && !/^F\d+$/.test(code)) {
    const hint = "Add Ctrl, Alt, Shift or Win. F-keys work on their own.";
    if (hotkeyCapture === "loadout") $("#loadout-error").textContent = hint;
    else toast(hint);
    return true;
  }
  setHotkey(hotkeyCapture, [...mods, code].join("+"));
  return true;
}

// Leaving the mouse pages ends a shortcut or key capture, and a recording
// (keeping what it has): side buttons and bound keys stay off while one runs.
function leaveMouse() {
  cancelMacroTest();
  setHotkeyCapture(null);
  cancelCombo();
  if (recording) stopRecording();
}

function onMouseState(payload) {
  if (mouseSaver.unsaved()) {
    // Keep edits the backend doesn't have yet; take only the profile switch.
    const config = { ...mcfg(), active: payload.config.active };
    M = { ...payload, config };
  } else {
    M = payload;
  }
  if (!mcfg().profiles.some((p) => p.id === mv.profileId)) mv.profileId = mcfg().active;
}
