"use strict";
// The shell: first-run setup, device rail, title bar tabs, home screen, app settings, events and boot.

let A = null; // app config: { setupDone, mouse, keyboard, headset }

const PAGES = {
  mouse: { title: () => PRODUCTS.mouse.name, tabs: [["profiles", "Profiles"], ["macros", "Macros"], ["device", "Device"]] },
  keyboard: { title: () => keyboardName(), tabs: [["keys", "Keys"], ["lighting", "Lighting"], ["macros", "Macros"], ["device", "Device"]] },
  headset: { title: () => PRODUCTS.headset.name, tabs: [["sound", "Sound"], ["mic", "Mic"], ["device", "Device"]] },
};
const DEVICE_ORDER = ["mouse", "keyboard", "headset"];
const devices = () => DEVICE_ORDER.filter((d) => A[d]);
const SETTINGS_TABS = [["general", "General"], ["appearance", "Appearance"], ["backup", "Backup"], ["diagnostics", "Diagnostics"]];

let autostart = false;
// Settings files kit couldn't use when it started (it kept them aside and used defaults).
let settingsProblems = [];
let upd = { current: "", available: null, notes: null, checking: false, checked: false, progress: null, error: null };
// Which page is open; remembered across window closes (the webview is destroyed on close).
const view = { page: "home", mouse: "profiles", keyboard: "keys", headset: "sound", settings: "general", ...JSON.parse(localStorage.getItem("kit.view") || "{}") };
// A remembered tab that no longer exists (the headset's Surround) opens the first one.
for (const [d, p] of Object.entries(PAGES)) if (!p.tabs.some(([id]) => id === view[d])) view[d] = p.tabs[0][0];

function go(page, tab) {
  if ($("#picker").open) $("#picker").close();
  if (view.page === "mouse" && (page !== "mouse" || tab !== view.mouse)) leaveMouse();
  if (view.page === "keyboard") leaveKeyboard();
  if (lightSlider) {
    lightSlider = null;
    keyboardSaver.save(0);
  }
  if (toneSlider) {
    toneSlider = null;
    cancelPreview();
    headsetSaver.save(0);
  }
  if (view.page === "keyboard" && view.keyboard === "macros") leaveMouse();
  const wasMic = onMicPage();
  view.page = page;
  if (tab) view[page] = tab;
  if (wasMic && !onMicPage()) leaveMic();
  localStorage.setItem("kit.view", JSON.stringify({ page: view.page, mouse: view.mouse, keyboard: view.keyboard, headset: view.headset }));
  render();
  $(".strip .sel")?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

// ---------- chrome ----------

let statusFrame = 0;
let statusOnPage = false;

// Full configuration events and local edits stay synchronous. Status-only
// bursts share a frame and can often update just the small device rail.
function queueStatus(visible) {
  statusOnPage ||= visible;
  if (statusFrame) return;
  statusFrame = requestAnimationFrame(() => {
    statusFrame = 0;
    if (statusOnPage) {
      hardwareChange = true;
      render();
    } else {
      renderRail();
      refreshPicker();
    }
  });
}

function render() {
  if (statusFrame) cancelAnimationFrame(statusFrame);
  statusFrame = 0;
  statusOnPage = false;
  if (!M || !H || !K || !A) return;
  document.body.classList.toggle("in-setup", !A.setupDone);
  renderUpdate();
  if (!A.setupDone) {
    morphChrome($("#rail"), "");
    morphChrome($("#tb-title"), "Setup");
    morphChrome($("#tabs"), "");
    morph($("#main"), setupPage());
    return;
  }
  // A page for a device that was removed in Settings goes home.
  if (PAGES[view.page] && !A[view.page]) view.page = "home";
  renderRail();
  renderTitle();
  morph($("#main"), pageHtml());
  if (view[view.page] === "macros") revealMacro();
  watchGraph();
  if (view.page === "keyboard" && view.keyboard === "lighting") watchLighting();
  flashChangedCells();
  refreshPicker();
}

function pageHtml() {
  switch (view.page) {
    case "mouse":
      return view.mouse === "macros" ? macrosPage() : view.mouse === "device" ? mouseDevicePage() : profilesPage();
    case "keyboard":
      return view.keyboard === "macros" ? macrosPage() : view.keyboard === "lighting" ? lightingPage() : view.keyboard === "device" ? keyboardDevicePage() : keysPage();
    case "headset":
      return view.headset === "mic" ? micPage() : view.headset === "device" ? headsetDevicePage() : soundPage();
    case "settings":
      return settingsPage();
    default:
      return homePage();
  }
}

function renderTitle() {
  const p = PAGES[view.page];
  morphChrome($("#tb-title"), p ? esc(p.title()) : view.page === "settings" ? "Settings" : "Home");
  const sections = view.page === "settings" ? SETTINGS_TABS : p?.tabs || [];
  const tabs = sections.map(([id, label]) => `<button class="tab ${view[view.page] === id ? "on" : ""}" ${view[view.page] === id ? 'aria-current="page"' : ""} data-act="go" data-page="${view.page}" data-tab="${id}">${label}</button>`).join("");
  morphChrome($("#tabs"), tabs);
}

// Always in the title bar: a quiet icon that checks for updates, which turns into a labelled
// button when a new version is waiting, and shows the download while it installs.
function renderUpdate() {
  syncEditLock();
  const el = $("#upd");
  if (!upd.current) {
    el.hidden = true;
    return;
  }
  el.hidden = false;
  let cls = "", title, html = icons.update;
  if (upd.progress != null) {
    cls = "busy";
    title = "kit restarts on its own when it's done.";
    html = `${icons.update}<span>Updating ${upd.progress}%</span>`;
  } else if (upd.available) {
    cls = "ready";
    title = `Update to kit ${upd.available} and restart. Your settings stay.${upd.notes ? `\n\n${upd.notes}` : ""}`;
    html = `${icons.download}<span>Update</span>`;
  } else if (upd.checking) {
    cls = "spin";
    title = "Checking for updates…";
  } else {
    title = `Check for updates (kit ${upd.current})`;
  }
  el.className = `tb-upd ${cls}`;
  el.disabled = upd.progress != null;
  el.title = title;
  el.setAttribute("aria-label", title);
  morphChrome(el, html);
}

function renderRail() {
  const bat = ({ battery: b, connected, charging }) => (!connected || b == null ? "" : `<span class="ri-bat ${b <= 15 && !charging ? "low" : ""}">${charging ? icons.bolt : ""}${b}%</span>`);
  const pip = (s) => `<span class="pip ${statusLevel(s)}"></span>`;
  const item = (page, inner, label) =>
    `<button class="rail-item ${view.page === page ? "on" : ""}" data-act="go" data-page="${page}" title="${label}" aria-label="${label}" ${view.page === page ? 'aria-current="page"' : ""}>${inner}</button>`;
  const dev = {
    mouse: () => {
      const d = M.device;
      return item("mouse", `${pip(mouseStatus())}<img src="${productImg("mouse")}" alt="" />${bat(d) || '<span class="ri-label">Mouse</span>'}`, PRODUCTS.mouse.name);
    },
    keyboard: () => {
      const s = kst();
      return item("keyboard", `${pip(keyStatus())}<img class="wide" src="${productImg("keyboard")}" alt="" />${bat(s) || '<span class="ri-label">Keyboard</span>'}`, keyboardName());
    },
    headset: () => {
      const h = H.headset;
      return item("headset", `${pip(headsetStatus())}<img src="${productImg("headset")}" alt="" />${bat(h) || '<span class="ri-label">Headset</span>'}`, PRODUCTS.headset.name);
    },
  };
  morphChrome(
    $("#rail"),
    item("home", `${icons.home}<span class="ri-label">Home</span>`, "Home") +
      devices().map((d) => dev[d]()).join("") +
      `<div class="rail-foot">${item("settings", `${upd.available ? '<span class="pip warn"></span>' : ""}${icons.gear}<span class="ri-label">Settings</span>`, "Settings")}</div>`,
  );
}

// ---------- first-run setup ----------
// Three steps: which devices (and colors) are here, which vendor apps to close, finish.

const setup = { step: 0, draft: null, found: null, detecting: false, vendors: null, autostart: true };

function setupDraft() {
  if (!setup.draft) {
    setup.draft = {
      mouse: A.mouse ? { ...A.mouse } : null,
      keyboard: A.keyboard ? { ...A.keyboard } : null,
      headset: A.headset ? { ...A.headset } : null,
      // Remember a choice even while its device is switched off.
      mouseColor: A.mouse?.color || "white",
      headsetColor: A.headset?.color || "white",
      keyboardModel: A.keyboard?.model || "nk65",
    };
  }
  return setup.draft;
}

async function detect() {
  setup.detecting = true;
  render();
  try {
    setup.found = await invoke("detect_devices");
  } catch {
    setup.found = { mouse: false, headset: false, keyboard: null };
  }
  setup.detecting = false;
  const d = setupDraft();
  // Preselect what is plugged in, the first time only.
  if (!setup.touched) {
    if (setup.found.mouse && !d.mouse) d.mouse = { color: d.mouseColor };
    if (setup.found.headset && !d.headset) d.headset = { color: d.headsetColor };
    if (setup.found.keyboard && !d.keyboard) {
      d.keyboardModel = setup.found.keyboard;
      d.keyboard = { model: d.keyboardModel, color: "white" };
    }
  }
  render();
}

async function checkVendors() {
  setup.vendors = await invoke("vendor_apps");
  render();
}

function setupPage() {
  const d = setupDraft();
  const steps = ["Your devices", "Close the old apps", "Finish"];
  const head = plate(
    steps.map((label, i) => ({
      span: 1,
      html: (end) => `<div class="cell step-cell ${i === setup.step ? "now" : ""} ${i < setup.step ? "done" : ""} ${end}"><div class="cap">Step ${i + 1}</div><div class="val text">${i < setup.step ? icons.check : ""}${label}</div></div>`,
    })),
    3,
    "steps-plate",
  );
  let body;
  if (setup.step === 0) body = setupDevices(d);
  else if (setup.step === 1) body = setupVendors(d);
  else body = setupFinish(d);
  return `<div class="page setup" data-key="setup-${setup.step}">
    <div class="setup-head">
      <div><h1 class="h1">${setup.step === 0 ? "Welcome to kit" : steps[setup.step]}</h1>
      <p class="hint">${setup.step === 0 ? "kit replaces G HUB, SteelSeries GG and VIA for the devices on this PC. Pick the ones you have; kit only shows those." : setup.step === 1 ? "kit talks to the devices directly. The vendor apps do too, and they fight over the same settings." : "That's it. You can change any of this later in Settings."}</p></div>
      ${head}
    </div>
    ${body}
  </div>`;
}

function setupDevices(d) {
  const found = setup.found;
  const foundMark = (yes) =>
    setup.detecting ? `<span class="off-mark">Looking…</span>` : !found ? "" : yes ? `<span class="live-mark">Plugged in</span>` : `<span class="off-mark warn">Not detected</span>`;
  const colorSeg = (dev) =>
    `<div class="seg">${["white", "black"].map((c) => `<button class="${d[`${dev}Color`] === c ? "on" : ""}" data-act="setup-color" data-dev="${dev}" data-v="${c}">${c === "white" ? "White" : "Black"}</button>`).join("")}</div>`;
  const card = (dev, name, img, imgCls, options, isFound) => {
    const on = !!d[dev];
    return `<section class="pick ${on ? "on" : ""}">
      <button class="pick-stage" data-act="setup-toggle" data-dev="${dev}" aria-pressed="${on}"><img class="${imgCls}" src="${img}" alt="${esc(name)}" /></button>
      <div class="pick-head"><h2 class="dev-name">${esc(name)}</h2>
        <label class="switch" title="On this PC"><input type="checkbox" data-field="setup-have" data-dev="${dev}" ${on ? "checked" : ""} aria-label="I have the ${esc(name)}" /><span></span></label></div>
      <div class="pick-line">${foundMark(isFound)}</div>
      <div class="pick-opts">${options}</div>
    </section>`;
  };
  const kbModel = d.keyboardModel;
  const kbSeg = `<div class="seg">${[["nk65", "NK65 Milkshake"], ["proxtkl", "PRO X TKL"]].map(([v, l]) => `<button class="${kbModel === v ? "on" : ""}" data-act="setup-kb" data-v="${v}">${l}</button>`).join("")}</div>`;
  return `<div class="picks">
      ${card("mouse", PRODUCTS.mouse.name, productImg("mouse", "side", d.mouseColor), "", colorSeg("mouse"), found?.mouse)}
      ${card("keyboard", PRODUCTS[kbModel].long, productImg("keyboard", null, kbModel), "wide", kbSeg, found?.keyboard === kbModel)}
      ${card("headset", PRODUCTS.headset.name, productImg("headset", null, d.headsetColor), "tall", colorSeg("headset"), found?.headset)}
    </div>
    <div class="setup-actions">
      <button class="btn quiet" data-act="setup-detect" ${setup.detecting ? "disabled" : ""}>${setup.detecting ? "Looking…" : "Look again"}</button>
      <span class="grow hint">${d.mouse || d.keyboard || d.headset ? "" : "Pick at least one device."}</span>
      <button class="btn" data-act="setup-next" ${d.mouse || d.keyboard || d.headset ? "" : "disabled"}>Next</button>
    </div>`;
}

function setupVendors(d) {
  const running = setup.vendors || [];
  const row = (name, why, how) => {
    const on = running.includes(name);
    return `<div class="row"><div><div class="rtitle">${name}</div><p class="hint">${why} ${how}</p></div>
      ${setup.vendors === null ? `<span class="off-mark">Checking…</span>` : on ? `<span class="warn-mark">Running</span>` : `<span class="ok-mark">${icons.check}Closed</span>`}</div>`;
  };
  const rows = [];
  if (d.mouse || d.keyboard?.model === "proxtkl") rows.push(row("Logitech G HUB", "It holds the Logitech receivers, so the mouse and keyboard won't answer kit.", "Quit it from its tray icon and turn off \"Start G HUB on system startup\", or uninstall it."));
  if (d.headset) rows.push(row("SteelSeries GG", "Sonar takes over your default audio devices and GG rewrites the headset's settings.", "Quit it from its tray icon, or uninstall it."));
  if (d.keyboard?.model === "nk65") rows.push(`<div class="row"><div><div class="rtitle">VIA</div><p class="hint">Close VIA's browser tab; kit now does its job, and two apps talking to the keyboard at once get in each other's way.</p></div><span class="muted">In your browser</span></div>`);
  const blocking = running.length > 0;
  return `<div class="setup-body">${rows.join("") || '<p class="hint">Nothing to close for these devices.</p>'}</div>
    <div class="setup-actions">
      <button class="btn quiet" data-act="setup-back">Back</button>
      <button class="btn quiet" data-act="setup-vendors">Check again</button>
      <span class="grow hint">${blocking ? "You can go on anyway; close them before using kit." : ""}</span>
      <button class="btn" data-act="setup-next">Next</button>
    </div>`;
}

function setupFinish(d) {
  const line = (dev, name, detail) => (d[dev] ? cell(`s-${dev}`, name, esc(detail), { span: 1, cls: "text" }) : cell(`s-${dev}`, name, "Not on this PC", { span: 1, cls: "text dim" }));
  const cap = (c) => c[0].toUpperCase() + c.slice(1);
  return `<div class="setup-body">
      ${plate([
        line("mouse", "Mouse", `${PRODUCTS.mouse.name} · ${cap(d.mouseColor)}`),
        line("keyboard", "Keyboard", PRODUCTS[d.keyboardModel].long),
        line("headset", "Headset", `${PRODUCTS.headset.name} · ${cap(d.headsetColor)}`),
      ], 3)}
      <div class="row" style="margin-top:18px">
        <div><div class="rtitle">Start kit with Windows</div><p class="hint">kit waits in the tray and puts your settings back on the devices whenever they wake up.</p></div>
        <label class="switch"><input type="checkbox" data-field="setup-autostart" ${setup.autostart ? "checked" : ""} aria-label="Launch at startup" /><span></span></label>
      </div>
    </div>
    <div class="setup-actions">
      <button class="btn quiet" data-act="setup-back">Back</button>
      <span class="grow"></span>
      <button class="btn" data-act="setup-finish">Open kit</button>
    </div>`;
}

function startSetup() {
  setup.step = 0;
  setup.draft = null;
  setup.touched = false;
  setup.found = null;
  setup.autostart = autostart;
  A = { ...A, setupDone: false };
  render();
  detect();
}

async function finishSetup() {
  const d = setupDraft();
  const config = {
    setupDone: true,
    mouse: d.mouse ? { color: d.mouseColor } : null,
    keyboard: d.keyboard ? { model: d.keyboardModel, color: "white" } : null,
    headset: d.headset ? { color: d.headsetColor } : null,
  };
  try {
    if (!(await flushSaves())) return;
    if (config.keyboard?.model !== A.keyboard?.model) lightingHistory.clear();
    await saveApp(config);
  } catch (err) {
    toast(`Couldn't save: ${err}`);
    return;
  }
  if (setup.autostart !== autostart) autostart = await invoke("set_autostart", { enabled: setup.autostart }).catch(() => autostart);
  K = await invoke("keyboard_state");
  setup.draft = null;
  go("home");
}

// ---------- settings ----------

function settingsPage() {
  const section = SETTINGS_TABS.find(([id]) => id === view.settings) || SETTINGS_TABS[0];
  const body = { general: generalSettings, appearance: themePicker, backup: backupSettings, diagnostics: diagnosticsSettings };
  return `<div class="page fpage settings" data-key="settings-${section[0]}"><div class="fpage-inner">
    <h1 class="h1">${section[1]}</h1>${body[section[0]]()}
    </div></div>`;
}

function generalSettings() {
  const deviceRow = (dev, name, detail) => `<div class="dev-line">
    ${detail ? `<img src="${productImg(dev)}" alt=""><span>${esc(name)}</span><span class="muted">${esc(detail)}</span>`
      : `<span class="muted">${cap(dev)} disabled</span>`}</div>`;
  const cap = (c) => (c ? c[0].toUpperCase() + c.slice(1) : "");
  return `${settingsProblems.map((p) => `<p class="hint warn">${esc(p)}</p>`).join("")}
    ${updateRow()}
    <div class="row">
      <div><div class="rtitle">Launch at startup</div><p class="hint">Start kit in the tray when you sign in to Windows.</p></div>
      <label class="switch"><input type="checkbox" data-field="autostart" ${autostart ? "checked" : ""} aria-label="Launch at startup" /><span></span></label>
    </div>
    <div class="row">
      <div><div class="rtitle">Battery on the taskbar</div><p class="hint">The headset's and mouse's battery next to the taskbar's icons, red at 15% or less. Click it to open kit.</p></div>
      <label class="switch"><input type="checkbox" data-field="taskbar-battery" ${A.hideTaskbarBattery ? "" : "checked"} aria-label="Battery on the taskbar" /><span></span></label>
    </div>

    <h2 class="h2">Devices</h2>
    <div class="row col">
      ${deviceRow("mouse", PRODUCTS.mouse.name, A.mouse && cap(A.mouse.color))}
      ${deviceRow("keyboard", A.keyboard ? keyboardName(true) : "", A.keyboard && (A.keyboard.model === "nk65" ? "VIA firmware" : "LIGHTSPEED"))}
      ${deviceRow("headset", PRODUCTS.headset.name, A.headset && cap(A.headset.color))}
      <div><button class="btn quiet" data-act="setup-again">Change devices…</button></div>
    </div>
    <h2 class="h2">Shortcuts</h2>
    <div class="row"><div class="rtitle">Quick switch</div>${hotkeyHtml("Ctrl+K")}</div>
    <div class="row"><div class="rtitle">Undo and redo in Sound, Lighting and Macros</div><div class="inline">${hotkeyHtml("Ctrl+Z")} ${hotkeyHtml("Ctrl+Shift+Z")}</div></div>
    <div class="row"><div class="rtitle">Go to a step in a long macro</div>${hotkeyHtml("Ctrl+G")}</div>
    ${A.loadouts.filter(l => l.hotkey).map(l => `<div class="row"><div class="rtitle">Loadout · ${esc(l.name)}</div>${hotkeyHtml(l.hotkey)}</div>`).join("")}
    ${errorsHtml()}
    <div class="row"><div class="rtitle">Full screen</div>${hotkeyHtml("F11")}</div>
    <p class="hint">Closing the window keeps kit running. Choose Quit in the tray menu to exit.</p>`;
}

function backupSettings() {
  return `<div class="row">
      <div><div class="rtitle">Export settings</div><p class="hint">Save profiles, macros, keymaps, lighting and EQ presets to one file. Your loadouts, theme and device choices stay on this PC.</p></div>
      <button class="btn quiet" data-act="settings-export">Export…</button>
    </div>
    <div class="row">
      <div><div class="rtitle">Import settings</div><p class="hint">Restore a backup, or bring in what's new from someone else's file.</p></div>
      <button class="btn quiet" data-act="settings-open" ${imp?.busy ? "disabled" : ""}>Import…</button>
    </div>
    ${importPanel()}

    <h2 class="h2">Files</h2>
    <dl class="kv">
      <dt>Mouse and macros</dt><dd class="path">${esc(M.configPath)}</dd>
      <dt>Keyboard</dt><dd class="path">${esc(K.configPath)}</dd>
      <dt>Headset</dt><dd class="path">${esc(H.configPath)}</dd>
    </dl>`;
}

function diagnosticsSettings() {
  return `<div class="row">
      <div><div class="rtitle">Save diagnostics</div><p class="hint">One text file to send along with a problem: versions, what kit sees of each device and of Windows audio, your settings and the end of kit's log. Nothing is sent anywhere by kit.</p></div>
      <button class="btn quiet" data-act="diagnostics-export">Save…</button>
    </div>
    <div class="row">
      <div><div class="rtitle">Log folder</div><p class="hint">kit's log, for when something went wrong a while ago.</p></div>
      <button class="btn quiet" data-act="open-log-folder">Open</button>
    </div>

    ${A.headset ? audioEffectsSection() : ""}`;
}

// ---------- audio effects ----------

// Noise suppression and kit's EQ run inside Windows' audio engine: how they're
// doing, a repair for when they aren't, and what the engine logged.
let repairing = false;
let repairError = null;

function audioEffectsSection() {
  const a = H.audio;
  const lines = [
    a.apoInstalled && `<div class="kv-row"><span class="cap">Noise suppression</span>${micHealthLine()}</div>`,
    a.eqApoInstalled && `<div class="kv-row"><span class="cap">kit's EQ</span>${eqHealthLine()}</div>`,
  ].filter(Boolean);
  return `<h2 class="h2">Audio effects</h2>
    <div class="row col">
      ${lines.length ? lines.join("") : `<p class="hint">Neither noise suppression (Mic page) nor kit's EQ (Sound page) is installed.</p>`}
      ${H.effectError ? `<div class="state-line bad">${esc(H.effectError)}</div>` : ""}
      <div class="row-head">
        <div><div class="rtitle">Repair</div><p class="hint">Puts noise suppression and kit's EQ back on the headset after a driver update, replaces missing or old files, takes them off devices they were left on and restarts Windows audio (sound stops for a second). Windows asks for permission once.</p></div>
        <button class="btn quiet" data-act="repair-effects" ${repairing ? "disabled" : ""}>${icons.shield}${repairing ? "Repairing…" : "Repair"}</button>
      </div>
      ${repairError ? `<div class="state-line bad">${esc(repairError)}</div>` : ""}
    </div>
    <div style="margin-top:10px"><button class="btn quiet" data-act="show-log">${hv.log === null ? "Show the audio engine's log" : "Refresh log"}</button></div>
    ${hv.log !== null ? `<div class="logbox">${esc(hv.log || "Empty: the audio engine hasn't loaded kit's effects yet.")}</div>` : ""}`;
}

handlers["repair-effects"] = async () => {
  repairing = true;
  repairError = null;
  render();
  try {
    const r = await invoke("repair_audio_effects");
    H = r.state;
    toast(r.done.length ? r.done.join(" ") : "Nothing needed fixing; Windows audio was restarted.", 6000);
  } catch (err) {
    repairError = String(err);
  } finally {
    repairing = false;
    render();
  }
};

// ---------- import ----------

// The file picked for import, and which of its parts are ticked.
let imp = null;

const fileName = (path) => path.split(/[\\/]/).pop();
const counted = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;

function importPanel() {
  if (!imp) return "";
  const { info } = imp;
  const part = (id, title, detail, usable = true, why = "") =>
    !info[id]
      ? ""
      : `<div class="row-head"><div><div class="rtitle">${title}</div><p class="hint">${usable ? detail : why}</p></div>
        <label class="switch"><input type="checkbox" data-field="import-part" data-part="${id}" ${imp[id] ? "checked" : ""} ${usable ? "" : "disabled"} aria-label="Import ${title}" /><span></span></label></div>`;
  const k = info.keyboard;
  const keyboard = k && (k.model === "nk65" ? `${counted(k.profiles, "key profile")}, ${counted(k.presets, "lighting preset")}` : counted(k.presets, "lighting preset"));
  const none = !imp.mouse && !imp.keyboard && !imp.headset;
  const off = imp.busy || none ? "disabled" : "";
  return `<div class="row col">
    <div><div class="rtitle">${esc(fileName(info.path))}</div><p class="hint">Exported from kit ${esc(info.version)}.</p></div>
    ${part("mouse", "Mouse and macros", info.mouse && `${counted(info.mouse.profiles, "profile")}, ${counted(info.mouse.macros, "macro")}`)}
    ${part("keyboard", "Keyboard", keyboard, k?.fits, k && `Made for a ${esc(PRODUCTS[k.model].name)}, so it can't go on ${A.keyboard ? "this keyboard" : "this PC"}.`)}
    ${imp.keyboard && k?.model === "nk65" && k.canAddKeymaps === false ? `<p class="hint warn">The firmware uses different keycodes. Add will import lighting only and skip the key profiles. Replace will translate key profiles for this keyboard.</p>` : ""}
    ${part("headset", "Headset", info.headset && `${counted(info.headset.presets, "EQ preset")} and its settings`)}
    <p class="hint">Add keeps everything you have and brings in what's new, without its shortcuts. Replace swaps what's ticked for the file's. Either way kit first saves your current settings as a before-import file next to the files below, keeping the last five.</p>
    <div class="btn-row">
      <button class="btn" data-act="settings-import" data-replace="" ${off}>Add to mine</button>
      <button class="btn quiet" data-act="settings-import" data-replace="1" ${off}>Replace mine</button>
      <button class="btn quiet" data-act="settings-cancel" ${imp.busy ? "disabled" : ""}>Cancel</button>
    </div>
  </div>`;
}

// Settings and loadouts share app.json. Merge with the last successful
// write, even if another control changed while that write was in flight.
let savingApp = null;
function saveApp(changes, prepare) {
  const save = async () => {
    // Keep prerequisite device writes inside the queue that Quit waits for.
    if (prepare) await prepare();
    A = await invoke("app_save", { config: { ...A, ...changes } });
  };
  const write = savingApp ? savingApp.then(save, save) : save();
  savingApp = write;
  return write.finally(() => {
    if (savingApp === write) savingApp = null;
  });
}

// What a save is still holding back has to reach the backend before it reads its settings.
async function flushSaves() {
  if (recording) await stopRecording();
  if (recording) return false;
  try {
    while (savingApp) await savingApp;
  } catch {
    return false; // The control that initiated the write shows its error.
  }
  return (await Promise.all([mouseSaver.flush(), flushKeyboard(), headsetSaver.flush()])).every(Boolean);
}

const THEMES = [
  ["graphite", "Graphite", "Warm graphite and label ink"],
  ["field", "Field", "Olive drab and stencil cream"],
  ["phosphor", "Phosphor", "Oscilloscope green on a dark tube"],
  ["blueprint", "Blueprint", "White lines on Prussian blue"],
  ["dark", "Dark", "Plain neutral dark"],
  ["light", "Light", "Plain neutral light"],
];

// Each card's sample sets data-theme, so it draws a small plate in that theme's own colours.
function themePicker() {
  const now = document.documentElement.dataset.theme;
  const card = ([id, name, about]) => `<button class="theme-card${id === now ? " on" : ""}" data-act="set-theme" data-id="${id}" aria-pressed="${id === now}">
      <span class="theme-sample" data-theme="${id}">
        <span class="ts-bar"><b>kit</b></span>
        <span class="plate ts-plate">
          <span class="cell"><span class="cap">DPI</span><span class="val">1600</span></span>
          <span class="cell r-end"><span class="cap">Status</span><span class="val text"><span class="live-mark">On</span></span></span>
        </span>
      </span>
      <span class="theme-name">${name}</span>
      <span class="theme-about">${about}</span>
    </button>`;
  return `<div class="row col"><div class="rtitle">Theme</div><div class="themes">${THEMES.map(card).join("")}</div></div>`;
}

// Release notes arrive as the "- " lines of UNRELEASED.md.
function releaseNotes() {
  const items = (upd.notes || "").split(/\r?\n/).map((l) => l.replace(/^\s*[-*]\s+/, "").trim()).filter(Boolean);
  if (!items.length) return "";
  return `<div class="update-notes"><div class="cap">What's new</div><ul>${items.map((i) => `<li>${esc(i)}</li>`).join("")}</ul></div>`;
}

function updateRow() {
  let title = `kit ${esc(upd.current)}`;
  let hint = "kit checks GitHub for a new version every few hours.";
  let notes = "";
  let btn = `<button class="btn quiet" data-act="check-update" ${upd.checking ? "disabled" : ""}>${upd.checking ? "Checking…" : "Check now"}</button>`;
  if (upd.progress != null) {
    title = `Updating to kit ${esc(upd.available)}`;
    hint = `Downloading, ${upd.progress}%. kit restarts on its own when it's done.`;
    btn = "";
  } else if (upd.available) {
    title = `kit ${esc(upd.available)} is available`;
    hint = `You have ${esc(upd.current)}. Updating restarts kit; your settings stay.`;
    notes = releaseNotes();
    btn = `<button class="btn" data-act="install-update">Update and restart</button>`;
  } else if (upd.error && upd.checked) {
    hint = `Couldn't check for updates: ${esc(upd.error)}`;
  } else if (upd.checked) {
    hint = "Up to date. kit checks GitHub for a new version every few hours.";
  }
  const head = `<div><div class="rtitle">${title}</div><p class="hint">${hint}</p></div>
      ${btn}`;
  return notes ? `<div class="row col"><div class="row-head">${head}</div>${notes}</div>` : `<div class="row">${head}</div>`;
}

// ---------- events ----------

Object.assign(handlers, {
  "win-min"() {
    appWindow.minimize();
  },
  "win-max"() {
    appWindow.toggleMaximize();
  },
  // Same as a native close: the webview is destroyed and the tray keeps running.
  "win-close"() {
    appWindow.close();
  },
  go(el) {
    if (el.dataset.page === "settings" && !el.dataset.tab && upd.available) view.settings = "general";
    go(el.dataset.page, el.dataset.tab);
  },
  "set-theme"(el) {
    document.documentElement.dataset.theme = el.dataset.id;
    localStorage.setItem("kit.theme", el.dataset.id);
    render();
  },
  "mouse-tab"(el) {
    go("mouse", el.dataset.tab);
  },
  "headset-tab"(el) {
    go("headset", el.dataset.tab);
  },
  async "check-update"() {
    upd = { ...upd, checking: true };
    render();
    upd = await invoke("check_update");
    render();
  },
  // The title bar's update button: installs a waiting update, otherwise checks GitHub now.
  async update() {
    if (upd.progress != null || upd.checking) return;
    if (upd.available) return handlers["install-update"]();
    await handlers["check-update"]();
    if (upd.available) toast(`kit ${upd.available} is available`);
    else if (upd.error) toast(`Couldn't check for updates: ${upd.error}`);
    else toast("kit is up to date");
  },
  async "install-update"() {
    await requestExit("update");
  },
  async "settings-export"() {
    if (!(await flushSaves())) return;
    const today = new Date().toLocaleDateString("sv"); // ISO-style, in local time
    try {
      const path = await invoke("settings_export", { fileName: `kit-settings-${today}.json` });
      if (path) toast(`Saved to ${fileName(path)}`);
    } catch (err) {
      toast(`Couldn't export: ${err}`);
    }
  },
  async "diagnostics-export"() {
    if (!(await flushSaves())) return;
    const today = new Date().toLocaleDateString("sv");
    try {
      const path = await invoke("diagnostics_export", { fileName: `kit-diagnostics-${today}.txt` });
      if (path) toast(`Saved to ${fileName(path)}`);
    } catch (err) {
      toast(`Couldn't save: ${err}`);
    }
  },
  "open-log-folder"() {
    invoke("open_log_folder").catch((err) => toast(`Couldn't open it: ${err}`));
  },
  async "settings-open"() {
    try {
      const info = await invoke("settings_open");
      if (!info) return;
      imp = { info, mouse: !!info.mouse, keyboard: !!info.keyboard?.fits, headset: !!info.headset, busy: false };
      render();
    } catch (err) {
      toast(err);
    }
  },
  async "settings-import"(el) {
    imp.busy = true;
    render();
    if (!(await flushSaves())) {
      imp.busy = false;
      render();
      return;
    }
    const { info, mouse, keyboard, headset } = imp;
    // An import can replace one device before another device fails to save.
    if (mouse) macroHistory.clear();
    if (keyboard) lightingHistory.clear();
    if (headset) eqHistory.clear();
    try {
      await invoke("settings_import", { path: info.path, mouse, keyboard, headset, replace: !!el.dataset.replace });
      imp = null;
      toast("Settings imported");
    } catch (err) {
      imp.busy = false;
      toast(`Couldn't import: ${err}`);
    }
    render();
  },
  "settings-cancel"() {
    imp = null;
    render();
  },
  async "show-log"() {
    hv.log = await invoke("apo_log");
    render();
  },
  "setup-toggle"(el) {
    toggleDevice(el.dataset.dev);
  },
  "setup-color"(el) {
    const d = setupDraft();
    d[`${el.dataset.dev}Color`] = el.dataset.v;
    d[el.dataset.dev] = { color: el.dataset.v };
    setup.touched = true;
    render();
  },
  "setup-kb"(el) {
    const d = setupDraft();
    d.keyboardModel = el.dataset.v;
    d.keyboard = { model: el.dataset.v, color: "white" };
    setup.touched = true;
    render();
  },
  "setup-detect"() {
    detect();
  },
  "setup-next"() {
    setup.step++;
    if (setup.step === 1) {
      setup.vendors = null;
      checkVendors();
    }
    render();
  },
  "setup-back"() {
    setup.step = Math.max(0, setup.step - 1);
    render();
  },
  "setup-vendors"() {
    checkVendors();
  },
  "setup-finish"() {
    finishSetup();
  },
  "setup-again"() {
    startSetup();
  },
});

function toggleDevice(dev, on) {
  const d = setupDraft();
  const want = on ?? !d[dev];
  if (!want) d[dev] = null;
  else if (dev === "keyboard") d.keyboard = { model: d.keyboardModel, color: "white" };
  else d[dev] = { color: d[`${dev}Color`] };
  setup.touched = true;
  render();
}

Object.assign(changeFields, {
  async "taskbar-battery"(el) {
    try {
      await saveApp({ hideTaskbarBattery: !el.checked });
    } catch (err) {
      toast(`Couldn't save: ${err}`);
    }
    render();
  },
  async autostart(el) {
    try {
      autostart = await invoke("set_autostart", { enabled: el.checked });
      toast(autostart ? "kit will start with Windows" : "kit won't start with Windows");
    } catch (err) {
      toast(`Couldn't change startup: ${err}`);
    }
    el.checked = autostart;
  },
  "import-part"(el) {
    imp[el.dataset.part] = el.checked;
    render();
  },
  "setup-have"(el) {
    toggleDevice(el.dataset.dev, el.checked);
  },
  "setup-autostart"(el) {
    setup.autostart = el.checked;
  },
});

document.addEventListener("click", (e) => {
  const el = e.target.closest("[data-act]");
  if (!el || el.disabled) return;
  const fn = handlers[el.dataset.act];
  if (fn) fn(el, e);
});

document.addEventListener("input", (e) => {
  const fn = inputFields[e.target.dataset.field];
  if (fn) fn(e.target);
});

document.addEventListener("change", (e) => {
  // Removing a focused editor can synchronously fire change on its old input.
  // Its value belongs to the previous preset and must not edit the new one.
  if (patching) return;
  const fn = changeFields[e.target.dataset.field];
  if (fn) fn(e.target);
});

document.addEventListener("keyup", (e) => {
  if (captureKeycodeUp(e)) return;
  forwardKey(e, false);
});

document.addEventListener("keydown", (e) => {
  if (editLocked) return;
  if ($("#picker").open) return pickerKeydown(e);
  if (captureKeycode(e)) return;
  if (forwardKey(e, true)) return;
  if (captureHotkey(e)) return;
  const jump = $("#step-jump");
  if (jump && !jump.disabled && e.ctrlKey && !e.altKey && !e.shiftKey && e.code === "KeyG") {
    e.preventDefault();
    jump.select();
    return;
  }
  if (e.key === "Enter" && e.target === jump) {
    e.preventDefault();
    jumpToStep();
    return;
  }
  if (A?.setupDone && e.ctrlKey && !e.altKey && !e.shiftKey && e.code === "KeyK") {
    e.preventDefault();
    if (!e.repeat) handlers["quick-open"]();
    return;
  }
  if (e.ctrlKey && !e.altKey && ["KeyZ", "KeyY"].includes(e.code) && !e.target.matches("input:not([type=range], [type=checkbox]), textarea, [contenteditable]")) {
    const direction = e.code === "KeyY" || e.shiftKey ? "redo" : "undo";
    const action = document.querySelector(`.history [data-act$="-${direction}"]`);
    if (action) {
      e.preventDefault();
      action.click();
      return;
    }
  }
  if (e.key === "F11" && !e.repeat) {
    e.preventDefault();
    appWindow.isFullscreen().then((f) => appWindow.setFullscreen(!f));
    return;
  }
  if (e.key === "Enter" && e.target.matches("input")) e.target.blur();
});

// ---------- window ----------

// Tray Quit and Update must wait for the same writes as Alt+F4. A tray
// action can arrive while the editor is minimized, even in the middle of a drag.
async function finishEdits() {
  if (imp?.busy) {
    toast("Wait for the import to finish.");
    return false;
  }
  cancelMacroTest();
  if (document.activeElement?.matches("input")) document.activeElement.blur();
  if (drag) endDrag();
  if (toneSlider) {
    toneSlider = null;
    cancelPreview();
    headsetSaver.save(0);
  }
  if (lightSlider) {
    lightSlider = null;
    keyboardSaver.save(0);
  }
  if (await flushSaves()) return true;
  if (picker.open && $("#loadout-error")) return false;
  showPicker("editor", `<header><h2 id="picker-title">Some changes couldn’t be saved</h2></header>
    <p class="hint">Keep the window open to retry your changes, or close and lose unsaved edits.</p>
    <footer><button class="btn quiet" data-act="discard-close">Close without saving</button>
    <button class="btn" data-act="picker-close">Keep editing</button></footer>`);
  return false;
}

let exiting = false, installingUpdate = false, editLocked = false;

// The installer exits directly after downloading. Keep the editor locked
// until then, even in a new window opened during a tray-initiated download.
function syncEditLock() {
  const updating = installingUpdate || upd.progress != null;
  const locked = exiting || updating || !!imp?.busy;
  if (editLocked !== locked) {
    editLocked = locked;
    for (const el of document.querySelectorAll(".shell, #tabs, .quick-open, #picker")) el.inert = locked;
  }
  const screen = $("#installing");
  if (screen.hidden === updating) screen.hidden = !updating;
  if (updating) $("#install-progress").value = upd.progress || 0;
}

async function requestExit(action) {
  if (installingUpdate || upd.progress != null) {
    if (action === "quit") await invoke("quit");
    return action !== "update";
  }
  if (exiting) return false;
  exiting = true;
  try {
    syncEditLock();
    if (!(await finishEdits())) {
      await appWindow.unminimize();
      await appWindow.setFocus();
      return false;
    }
    if (action === "quit") await invoke("quit");
    if (action === "update") {
      if (picker.open) picker.close();
      stopListening();
      setHotkeyCapture(null);
      cancelCombo();
      installingUpdate = true;
      syncEditLock();
      await invoke("install_update");
    }
    return true;
  } catch (err) {
    toast(`${action === "update" ? "Update failed" : "Couldn't close kit"}: ${err}`);
    return false;
  } finally {
    exiting = installingUpdate = false;
    syncEditLock();
  }
}

appWindow.onCloseRequested(async (event) => {
  if (!(await requestExit("close"))) event.preventDefault();
});
handlers["discard-close"] = () => appWindow.destroy();

document.addEventListener("wheel", (e) => {
  const strip = e.target.closest(".strip");
  if (!strip || strip.scrollWidth <= strip.clientWidth || e.deltaX || e.ctrlKey) return;
  strip.scrollLeft += e.deltaY;
  e.preventDefault();
}, { passive: false });

// The maximize button swaps to a restore icon while the window fills the screen
// (maximized, or fullscreen with F11).
const MAX_ICON = '<svg viewBox="0 0 12 12"><rect x="1.5" y="1.5" width="9" height="9" /></svg>';
const RESTORE_ICON = '<svg viewBox="0 0 12 12"><rect x="1.5" y="3.5" width="7" height="7" /><path d="M3.5 3.5v-2h7v7h-2" /></svg>';

async function syncMaxButton() {
  const [max, full] = await Promise.all([appWindow.isMaximized(), appWindow.isFullscreen()]);
  const btn = document.getElementById("win-max");
  const filled = max || full;
  btn.innerHTML = filled ? RESTORE_ICON : MAX_ICON;
  btn.title = full ? "Exit full screen (F11)" : filled ? "Restore" : "Maximize";
  btn.dataset.act = full ? "win-unfull" : "win-max";
  document.body.classList.toggle("filled", filled);
}
handlers["win-unfull"] = () => appWindow.setFullscreen(false);
appWindow.onResized(syncMaxButton);
syncMaxButton();

// ---------- boot ----------

(async () => {
  // Subscribe before taking the snapshots. A battery or connection change
  // between the two may be the worker's last event for hours.
  let pending = [];
  const subscribe = (name, handler) => listen(name, ({payload}) => {
    if (pending) pending.push([handler, payload]);
    else return handler(payload);
  });
  const state = (fn) => (p) => {
    fn(p);
    if (!A.setupDone) return;
    hardwareChange = true;
    // A window-initiated switch already renders once all workers reply.
    if (!switching && !imp?.busy) render();
  };
  const status = (device, fn) => (p) => {
    const bindingsChanged = fn(p);
    if (!A.setupDone) return;
    const macros = view[view.page] === "macros";
    const visible = view.page === "home" || (view.page === device && !macros) || (macros && bindingsChanged)
      || (device === "headset" && view.page === "settings" && view.settings === "diagnostics");
    queueStatus(visible);
  };
  const snapshots = Promise.all([
    subscribe("mouse-state", state(onMouseState)),
    subscribe("stop-macros", cancelMacroTest),
    subscribe("tray-action", requestExit),
    subscribe("mouse", status("mouse", p => { M.device = p; })),
    subscribe("keyboard-state", state(onKeyboardState)),
    subscribe("keyboard", status("keyboard", onKeyboardStatus)),
    subscribe("headset-state", state(onHeadsetState)),
    subscribe("noise-suppression", state(on => { hcfg().mic.denoise = on; })),
    subscribe("headset", status("headset", p => { H.headset = p; })),
    subscribe("audio", status("headset", p => { H.audio = p; })),
    subscribe("audio-write-error", message => {
      H.effectError = message;
      if (message) toast(message, 7000);
      if (view.page === "settings" && view.settings === "diagnostics") render();
    }),
    subscribe("mic-test", onMicTest),
    subscribe("update", p => {
      upd = p;
      if (view.page === "settings" && view.settings === "general") render();
      else {
        renderUpdate();
        if (A.setupDone) renderRail();
      }
    }),
  ]).then(() => Promise.all([
    invoke("mouse_state"), invoke("headset_state"), invoke("keyboard_state"), invoke("update_state"),
  ]));
  [[M, H, K, upd], A, autostart, settingsProblems] = await Promise.all([
    snapshots, invoke("app_config"), invoke("get_autostart"), invoke("settings_problems").catch(() => []),
  ]);
  settingsProblems ||= [];
  if (settingsProblems.length) toast("Some settings couldn't be read, so kit started with defaults. Settings has the details.", 8000);
  mv.profileId = mcfg().active;
  for (const [handler, payload] of pending) handler(payload);
  pending = null;
  await invoke("editor_ready");
  render();
  if (!A.setupDone) detect();
})();
