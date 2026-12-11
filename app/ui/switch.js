"use strict";
// Quick switch, Home selectors and saved loadouts share a catalog of available choices.
const picker = $("#picker");
let switching = false;
let matches = [];
let highlight = 0;
let editing = null;

function sourceKeys() {
  const keys = [];
  if (A.mouse) keys.push("mouse");
  if (A.keyboard) {
    if (isNk()) keys.push("keys");
    keys.push("lighting");
  }
  if (A.headset) keys.push("headset");
  return keys;
}

function switchSource(key) {
  const disabled = kst().flashing || kst().restore != null ? "Finish the keyboard firmware update first." : "";
  switch (key) {
    case "mouse": return { label: "Mouse profile", icon: "mouse", id: mcfg().active, items: mcfg().profiles, apply: activateProfile };
    case "keys": return { label: "Key profile", icon: "key", id: kcfg().activeProfile, items: kcfg().profiles, apply: activateKeyProfile, disabled };
    case "lighting": return { label: "Lighting preset", icon: "brush", id: kcfg().active, items: kcfg().presets, apply: activateLighting, disabled };
    case "headset": return { label: "EQ preset", icon: "equalizer", id: hcfg().active, items: hcfg().presets, apply: activatePreset };
  }
}

function loadoutInfo(item) {
  const names = [];
  let active = true;
  const keys = sourceKeys();
  for (const key of ["mouse", "keys", "lighting", "headset"]) {
    if (item[key] == null) continue;
    const source = switchSource(key);
    const wrongBoard = (key === "keys" || key === "lighting") && item.keyboard !== A.keyboard?.model;
    const target = source.items.find((p) => p.id === item[key]);
    if (!keys.includes(key) || wrongBoard || !target) return { disabled: `${source.label} unavailable. Edit this loadout.` };
    if (source.id !== target.id) {
      if (source.disabled) return { disabled: source.disabled };
      active = false;
    }
    names.push(target.name || "Untitled");
  }
  return names.length ? { active, detail: names.join("  /  ") } : { disabled: "No selections. Edit this loadout." };
}
const matchesLoadout = (item) => loadoutInfo(item).active;

async function switchTo(key, id) {
  if (switching) return;
  switching = true;
  render();
  try {
    if (!(await flushSaves())) return;
    if (key === "loadout") {
      const item = A.loadouts.find((p) => p.id === id);
      if (!item || matchesLoadout(item)) return;
      await invoke("activate_loadout", { id });
      if (item.mouse) mv.profileId = item.mouse;
      if (item.keys) kv.profileId = item.keys;
      if (item.lighting) kv.fxGroup = null;
      toast(`Switched to ${item.name}`);
    } else {
      const source = switchSource(key);
      if (source.disabled) return toast(source.disabled);
      if (id !== source.id) await source.apply(id);
      if (switchSource(key).id !== id) return toast(`Couldn't switch ${source.label.toLowerCase()}`);
      if (key === "mouse") mv.profileId = id;
      if (key === "keys") kv.profileId = id;
    }
  } catch (err) {
    toast(`Couldn't switch. ${err}`, 5000);
  } finally {
    switching = false;
    render();
    $(".strip .sel")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
}

changeFields["quick-choice"] = (el) => switchTo(el.dataset.source, el.value);

function quickEntries(loadoutsOnly) {
  const entries = A.loadouts.map((item) => ({
    ...loadoutInfo(item), name: item.name, label: "Loadout", icon: "layers", edit: item.id,
    run: () => switchTo("loadout", item.id),
  }));
  if (loadoutsOnly) return entries;
  for (const key of sourceKeys()) {
    const { label, items, id, disabled, icon } = switchSource(key);
    for (const p of items) {
      entries.push({ name: p.name || "Untitled", label, icon, active: p.id === id, disabled, run: () => switchTo(key, p.id) });
    }
  }
  for (const page of devices()) {
    for (const [tab, name] of PAGES[page].tabs) {
      const icon = page === "keyboard" ? "key" : page;
      const terms = { profiles: "DPI sensitivity polling rate buttons", keys: "bindings keymap", lighting: "brightness color", sound: "equalizer EQ", mic: "sidetone noise suppression test" };
      entries.push({ name, icon, label: `Open ${page}`, search: `${PAGES[page].title()} ${terms[tab] || ""}`, run: () => go(page, tab) });
    }
  }
  if (A.mouse || A.keyboard) {
    for (const m of mcfg().macros) entries.push({ name: m.name || "Untitled", label: "Edit macro", icon: "layers", run: () => {
      mv.macroId = m.id;
      go(A.mouse ? "mouse" : "keyboard", "macros");
    } });
  }
  entries.push({ name: "Home", label: "Open", icon: "home", run: () => go("home") });
  const tags = { general: "updates devices startup shortcuts taskbar", appearance: "theme", backup: "import export files", diagnostics: "logs audio effects repair" };
  for (const [id, name] of SETTINGS_TABS) {
    entries.push({ name, label: "Settings", icon: "gear", search: tags[id], run: () => go("settings", id) });
  }
  return entries;
}

const closePickerButton = `<button class="tbtn" data-act="picker-close" aria-label="Close">${icons.x}</button>`;

function showPicker(mode, html) {
  picker.dataset.mode = mode;
  picker.innerHTML = html;
  if (!picker.open) picker.showModal();
}

function openSwitch(loadoutsOnly) {
  if (!A?.setupDone || switching || imp?.busy) return;
  if (recording || keyCapture || hotkeyCapture || kv.listening || drag || toneSlider || lightSlider || kv.painting) {
    return toast("Finish recording or editing first.");
  }
  highlight = 0;
  showPicker(loadoutsOnly ? "loadouts" : "quick", `<header>
      <h2 id="picker-title">${loadoutsOnly ? "Loadouts" : "Quick switch"}</h2>${closePickerButton}
    </header>
    <input id="quick-search" class="field" autocomplete="off" spellcheck="false" autofocus
      role="combobox" aria-expanded="true" aria-controls="quick-results" aria-label="Search"
      placeholder="${loadoutsOnly ? "Find a loadout" : "Find a profile, preset, macro or page"}" />
    <div id="quick-results" role="listbox" aria-label="Matches"></div>
    <footer><span><kbd>↑</kbd> <kbd>↓</kbd> Navigate</span><span><kbd>Enter</kbd> Select</span><span><kbd>Esc</kbd> Close</span>
      ${loadoutsOnly ? `<button class="tbtn" data-act="save-loadout">${icons.plus}New</button>` : ""}</footer>`);
  $("#quick-search").addEventListener("input", () => {
    highlight = 0;
    refreshPicker();
    $("#quick-results").scrollTop = 0;
  });
  refreshPicker();
  $("#quick-search").focus();
}

function refreshPicker() {
  if (!picker.open || !$("#quick-search")) return;
  const query = $("#quick-search").value.trim().toLowerCase().split(/\s+/);
  matches = quickEntries(picker.dataset.mode === "loadouts").filter((row) => {
    const text = [row.name, row.label, row.search, row.detail].join(" ").toLowerCase();
    return query.every((word) => text.includes(word));
  });
  if (query[0]) matches.sort((a, b) => Number(b.name.toLowerCase().startsWith(query[0])) - Number(a.name.toLowerCase().startsWith(query[0])));
  highlight = clamp(highlight, 0, Math.max(0, matches.length - 1));
  morph($("#quick-results"), matches.map((item, i) => `<div class="quick-row">
    <button id="match-${i}" data-act="choose" data-i="${i}" role="option" aria-selected="${i === highlight}" tabindex="-1" ${item.disabled ? "disabled" : ""}>
      ${icons[item.icon]}<span class="quick-name">${esc(item.name)}
      ${item.detail || item.disabled ? `<small>${esc(item.disabled || item.detail)}</small>` : ""}</span>
      ${item.active ? icons.check : ""}<span class="quick-label">${item.label}</span>
    </button>${item.edit ? `<button class="tbtn" data-act="edit-loadout" data-id="${esc(item.edit)}" aria-label="Edit ${esc(item.name)}">Edit</button>` : ""}
  </div>`).join("") || '<p class="hint">No matches. Try a different name.</p>');
  $("#quick-search").setAttribute("aria-activedescendant", matches.length ? `match-${highlight}` : "");
}

function chooseMatch(i) {
  const entry = matches[i];
  if (!entry || entry.disabled) return;
  picker.close();
  entry.run();
}

function pickerKeydown(e) {
  if (e.isComposing) return;
  if (e.target.id === "loadout-name" && e.key === "Enter") {
    e.preventDefault();
    $('[data-act="commit-loadout"]').click();
  }
  if (e.target.id !== "quick-search" || !matches.length) return;
  if (e.key === "Enter") {
    e.preventDefault();
    chooseMatch(highlight);
  } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
    e.preventDefault();
    $(`#match-${highlight}`).setAttribute("aria-selected", "false");
    highlight = (highlight + (e.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length;
    const el = $(`#match-${highlight}`);
    el.setAttribute("aria-selected", "true");
    e.target.setAttribute("aria-activedescendant", el.id);
    el.scrollIntoView({ block: "nearest" });
  }
}

function editLoadout(item) {
  editing = item;
  const choices = sourceKeys().map((key) => {
    const { label, items, id } = switchSource(key);
    const wrongBoard = item && (key === "keys" || key === "lighting") && item.keyboard !== A.keyboard?.model;
    const chosen = item ? (wrongBoard ? null : item[key]) : id;
    const missing = !items.some((p) => p.id === chosen);
    return `<label class="loadout-field">${label}<select data-choice="${key}">
      <option value="" ${missing ? "selected" : ""}>Leave unchanged</option>
      ${items.map((p) => `<option value="${esc(p.id)}" ${chosen === p.id ? "selected" : ""}>${esc(p.name || "Untitled")}</option>`).join("")}
    </select></label>`;
  });
  showPicker("editor", `<header><h2 id="picker-title">${item ? "Edit loadout" : "Save loadout"}</h2>${closePickerButton}</header>
    <p class="hint">Switch these selections together from Home, Quick switch or the tray. Loadouts stay on this PC.</p>
    <input id="loadout-name" aria-label="Loadout name" class="field" value="${esc(item?.name)}" placeholder="Loadout name" maxlength="40" autocomplete="off">
    ${choices.join("")}<p id="loadout-error" role="alert" class="error"></p>
    <footer>${item ? `<button class="tbtn danger" data-act="remove-loadout">${icons.trash}Delete</button>` : ""}
      <button class="btn quiet" data-act="picker-close">Cancel</button>
      <button class="btn" data-act="commit-loadout">Save</button>
    </footer>`);
  $("#loadout-name").select();
}

async function saveLoadouts(loadouts) {
  const error = $("#loadout-error");
  for (const el of picker.querySelectorAll("button")) el.disabled = true;
  try {
    A = await invoke("app_save", { config: { ...A, loadouts } });
    if (error.isConnected) picker.close();
    render();
  } catch (err) {
    if (!picker.open || !error.isConnected) return toast(String(err));
    error.textContent = String(err);
    for (const el of picker.querySelectorAll("button")) el.disabled = false;
  }
}

Object.assign(handlers, {
  "quick-open": () => openSwitch(false),
  loadouts: () => openSwitch(true),
  "picker-close": () => picker.close(),
  choose: (el) => chooseMatch(Number(el.dataset.i)),
  "save-loadout": () => editLoadout(null),
  "edit-loadout": (el) => editLoadout(A.loadouts.find((p) => p.id === el.dataset.id)),
  "commit-loadout"() {
    const name = $("#loadout-name").value.trim();
    const error = $("#loadout-error");
    if (!name) return error.textContent = "Enter a loadout name.";
    if (A.loadouts.some((p) => p.id !== editing?.id && p.name.toLowerCase() === name.toLowerCase())) {
      return error.textContent = "That name is already in use.";
    }
    const item = { id: editing?.id || newId(), name };
    for (const el of picker.querySelectorAll("[data-choice]")) item[el.dataset.choice] = el.value || null;
    if (!sourceKeys().some((key) => item[key])) return error.textContent = "Choose at least one profile or preset.";
    item.keyboard = item.keys || item.lighting ? A.keyboard.model : null;
    saveLoadouts(editing ? A.loadouts.map((p) => p.id === item.id ? item : p) : [...A.loadouts, item]);
  },
  "remove-loadout"(el) {
    if (!el.classList.contains("confirm")) {
      el.classList.add("confirm");
      el.textContent = "Confirm delete";
      setTimeout(() => {
        el.classList.remove("confirm");
        el.innerHTML = icons.trash + "Delete";
      }, 3000);
      return;
    }
    saveLoadouts(A.loadouts.filter((item) => item.id !== editing.id));
  },
});
picker.addEventListener("click", (e) => {
  if (e.target !== picker) return;
  const rect = picker.getBoundingClientRect();
  if (e.clientX < rect.left || e.clientX > rect.right || e.clientY < rect.top || e.clientY > rect.bottom) picker.close();
});
picker.addEventListener("close", () => {
  if (picker.open) return;
  matches = [];
  editing = null;
  picker.replaceChildren();
});
