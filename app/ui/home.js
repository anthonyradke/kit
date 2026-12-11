"use strict";
// The device shelf uses the same profiles, effects and EQ math as the editors.

function homePage() {
  const list = devices();
  if (!list.length) return `<section class="empty"><b>No devices picked</b>
    Choose which devices are on this PC.<br><button class="btn" data-act="go" data-page="settings">Open settings</button></section>`;
  const active = A.loadouts.find(matchesLoadout);
  return `<div class="page home" data-key="home">
    <header class="home-head">
      <h1>Devices</h1>
      <div class="home-actions">
        ${A.loadouts.length ? `<button class="btn quiet loadout-btn" data-act="loadouts" aria-haspopup="dialog">
          ${icons.layers}<span>${esc(active?.name || "Loadouts")}</span>${icons.chevron}</button>` : ""}
        <button class="btn quiet" data-act="save-loadout" aria-haspopup="dialog">${A.loadouts.length ? icons.plus : icons.layers}Save loadout</button>
      </div>
    </header>
    <div class="shelf" style="--n:${list.length}">${list.map(homeDevice).join("")}</div>
  </div>`;
}

function powerReadout(device, wired) {
  if (wired) return `<span class="power"><svg viewBox="0 0 24 24"><path d="M9 2v5m6-5v5M6 7h12v3a6 6 0 0 1-12 0zM12 16v6"/></svg>USB</span>`;
  const { connected, battery: b, charging } = device;
  if (!connected || b == null) return "";
  return `<span class="power ${b <= 15 && !charging ? "low" : ""}" title="${charging ? "Charging" : "Battery"}">
    ${charging ? icons.bolt : ""}${b}%<svg class="battery" viewBox="0 0 27 14" aria-hidden="true">
      <rect x="1" y="1" width="21" height="12" rx="2"/><path d="M25 5v4"/>
      <rect x="3.5" y="3.5" width="${clamp(b, 0, 100) * .16}" height="7" rx=".7" stroke="none" fill="currentColor"/>
    </svg></span>`;
}

// Small previews use the actual stages, a still of the keyboard lighting,
// and the combined response of all enabled EQ bands and tone controls.
function stagePreview(p) {
  const selected = M.dpiStage;
  return `<span class="stage-preview">${p.dpiStages.map((dpi, i) =>
    `<i class="${i === selected ? "selected" : ""}" style="height:${6 + 22 * Math.log(dpi / 100) / Math.log(256)}px"></i>`).join("")}</span>`;
}

function sensitivity(p) {
  const live = M.device.connected && M.device.dpi;
  const current = live || p.dpiStages[M.dpiStage] || p.dpiStages[p.dpiIndex];
  const choices = p.dpiStages.map((dpi, i) => `<option value="${i}" ${i === M.dpiStage ? "selected" : ""}>
    ${dpi} DPI${i === p.dpiIndex ? " · default" : ""}</option>`).join("");
  return {
    span: 1,
    html: (end) => `<label class="cell stage-switch ${end}" data-cell="m-dpi" title="Switch DPI until you change profiles. The saved default stays the same.">
      <span class="cap">Sensitivity${live ? " · live" : ""}</span>
      <span class="val">${current}<small>DPI</small>${p.dpiStages.length > 1 ? icons.chevron : ""}</span>
      ${p.dpiStages.length > 1 ? `<select data-field="quick-dpi" data-profile="${esc(p.id)}" aria-label="Temporary DPI stage">${choices}</select>` : ""}
    </label>`,
  };
}

changeFields["quick-dpi"] = async (el) => {
  const profile = el.dataset.profile;
  const stage = Number(el.value);
  if (!(await mouseSaver.flush())) return;
  try {
    await invoke("select_dpi_stage", { profile, stage });
  } catch (err) {
    toast(String(err));
    render();
  }
};

function curvePreview(p) {
  const coeff = heardBands(p).map(coeffs);
  const points = Array.from({ length: 65 }, (_, i) => {
    const freq = F_MIN * Math.pow(F_MAX / F_MIN, i / 64);
    const gain = coeff.reduce((sum, c) => sum + bandDb(c, freq), 0);
    return `${i},${(16 - clamp(gain, -10, 10) * 1.4).toFixed(1)}`;
  });
  return `<svg class="curve-preview" viewBox="0 0 64 32"><path d="M0 16h64" stroke="var(--rule-3)" stroke-dasharray="2 3"/><polyline points="${points.join(" ")}"/></svg>`;
}

function homeChoice(key, preview = "", caption = "") {
  const { label, items, id, disabled } = switchSource(key);
  const name = items.find((p) => p.id === id)?.name || "Untitled";
  return `<label class="home-choice" data-cell="choice-${key}" title="${esc(disabled || name)}">
    <span class="choice-text"><span class="cap">${caption || label}</span><span class="val">${esc(name)}</span></span>
    <span class="mini" aria-hidden="true">${preview}</span>${icons.chevron}
    <select data-field="quick-choice" data-source="${key}" aria-label="${label}" ${disabled || switching ? "disabled" : ""}>
      ${items.map((p) => `<option value="${esc(p.id)}" ${id === p.id ? "selected" : ""}>${esc(p.name || "Untitled")}</option>`).join("")}
    </select>
  </label>`;
}

function homeDevice(page) {
  const mouse = page === "mouse", keyboard = page === "keyboard";
  const device = mouse ? M.device : keyboard ? kst() : H.headset;
  const status = mouse ? mouseStatus() : keyboard ? keyStatus() : headsetStatus();
  const brand = mouse ? "Logitech" : keyboard ? (isNk() ? "NovelKeys" : "Logitech") : "SteelSeries";
  const name = keyboard && isNk() ? "NK65 Milkshake" : PAGES[page].title();
  const model = keyboard ? A.keyboard.model : page;
  const jump = (tab, label, icon, cls = "") => `<button class="btn ${cls}" data-act="home-open" data-page="${page}" data-tab="${tab}">${icons[icon]}${label}</button>`;
  let choice, metrics, extra, actions;
  if (mouse) {
    const p = mcfg().profiles.find((p) => p.id === mcfg().active) || mcfg().profiles[0];
    choice = homeChoice("mouse", stagePreview(p));
    const rate = M.device.connected && M.device.rate;
    metrics = [sensitivity(p), cell("m-rate", "Report rate", `${rate || p.reportRate}<small>Hz</small>`, { cls: rate ? "" : "dim" })];
    const binding = (side) => p[side].type === "default" ? SIDE_NAMES[side] : actionSummary(p, side);
    const names = `${binding("back")} / ${binding("forward")}`;
    extra = `<button class="home-line" data-act="home-open" data-page="mouse" data-tab="profiles" title="${esc(names)}">
      <span class="cap">Side buttons</span><span class="val">${esc(names)}</span>${icons.next}</button>`;
    actions = jump("profiles", "Profiles", "mouse") + jump("macros", "Macros", "layers", "quiet");
  } else if (keyboard) {
    const p = lightPreset();
    choice = homeChoice("lighting", `<img class="light-preview" alt="" src="${lightingThumbnail(p)}">`);
    metrics = [
      cell("k-fx", "Effect", esc(fxOf(p)?.name || "Unknown"), { cls: "text" }),
      cell("k-bright", kst().lightsAsleep ? "Brightness · idle" : "Brightness", `<span id="v-light-bright">${p.brightness}%</span>${slider("light-bright", p.brightness, 100, !!switchSource("lighting").disabled, "Brightness")}`, { cls: "adjust" }),
    ];
    extra = isNk() ? homeChoice("keys") :
      `<button class="home-line" data-act="home-open" data-page="keyboard" data-tab="keys">
        <span class="cap">Custom bindings</span><span class="val">${counted(kcfg().bindings.length, "key")}</span>${icons.next}</button>`;
    actions = jump("keys", "Keys", "key") + jump("lighting", "Lighting", "brush", "quiet");
  } else {
    const { audio } = H;
    const eq = !audio.eqApoInstalled ? " · not installed" : eqHealth().level === "bad" ? " · check EQ" : "";
    choice = homeChoice("headset", curvePreview(preset()), `EQ preset${eq}`);
    const { mic, headset } = hcfg();
    const clean = audio.apoInstalled && mic.denoise;
    const health = micHealth();
    const micLabel = !audio.apoInstalled ? "Not set up" : !clean ? "Off" :
      ["bad", "warn"].includes(health.level) ? "Bypass" : `${mic.strength}<small>%</small>`;
    metrics = [
      cell("h-mic", "Noise suppression", `<span>${micLabel}</span>${audio.apoInstalled ? `<label class="switch"><input type="checkbox" aria-label="Noise suppression" data-field="denoise" ${clean ? "checked" : ""}><span></span></label>` : ""}`, { cls: `adjust ${micLabel === "Bypass" ? "warn" : ""}` }),
      cell("h-side", "Sidetone", `<span id="v-sidetone">${headset.sidetone || "Off"}</span>${slider("sidetone", headset.sidetone, 10, false, "Sidetone")}`, { cls: "adjust" }),
    ];
    const label = !audio.output ? "Not connected" : audio.headsetIsDefault ? "This headset" : "Use headset";
    extra = `<button class="home-line" ${audio.output && !audio.headsetIsDefault ? 'data-act="use-headset"' : 'data-act="home-open" data-page="headset" data-tab="device"'}>
      <span class="cap">Windows default</span><span class="val">${label}</span>${icons.next}</button>`;
    actions = jump("sound", "Sound", "equalizer") + jump("mic", "Mic", "mic", "quiet");
  }
  return `<section class="dev" data-key="home-${page}">
    <div class="dev-status" data-cell="status"><span class="val">${statusMark(status)}</span>
      <span data-cell="power"><span class="val">${powerReadout(device, keyboard && isNk())}</span></span></div>
    <button class="stage shot-${model} ${A[page].color === "black" ? "black" : ""}" data-act="home-open" data-page="${page}" aria-label="Open ${esc(name)}">
      <img src="${productImg(page)}" alt="" />
    </button>
    <div class="device-title">
      <div><span class="maker">${brand}</span><h2>${esc(name)}</h2></div>
      <button class="tbtn" data-act="go" data-page="${page}" data-tab="device" aria-label="${esc(name)} device settings" title="Device settings">${icons.gear}</button>
    </div>
    <div class="dev-hint">${esc(status.hint || "")}</div>
    <div class="home-plate">${choice}<div data-key="${keyboard ? esc(kcfg().active) : page}">${plate(metrics, 2)}</div>${extra}</div>
    <div class="dev-actions">${actions}</div>
  </section>`;
}

handlers["home-open"] = (el) => {
  const page = el.dataset.page;
  if (page === "mouse") mv.profileId = mcfg().active;
  if (page === "keyboard") kv.profileId = kcfg().activeProfile;
  go(page, el.dataset.tab || PAGES[page].tabs[0][0]);
};
