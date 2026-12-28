"use strict";
// Quick switch, Home selectors and saved loadouts share a catalog of available choices.
const picker = $("#picker");
let switching = false;
let matches = [];
let highlight = 0;
let editing = null;
let loadoutShortcut = null;
let quick = null;
const QUICK_ROW = 48;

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

function loadoutInfo(item, byId) {
  const names = [];
  const keys = byId ? null : sourceKeys();
  let active = true;
  for (const key of ["mouse", "keys", "lighting", "headset"]) {
    if (item[key] == null) continue;
    const source = switchSource(key);
    const wrongBoard = (key === "keys" || key === "lighting") && item.keyboard !== A.keyboard?.model;
    const target = byId ? byId[key]?.get(item[key]) : keys.includes(key) && source.items.find((p) => p.id === item[key]);
    if (wrongBoard || !target) return { disabled: `${source.label} unavailable. Edit this loadout.` };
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
      if (!item) return;
      const info = loadoutInfo(item);
      if (info.disabled) return toast(info.disabled);
      if (info.active) return;
      await invoke("activate_loadout", { id });
      if (item.mouse) mv.profileId = item.mouse;
      if (item.keys) kv.profileId = item.keys;
      if (item.lighting) kv.fxGroup = null;
      toast(`Switched to ${item.name}`);
    } else {
      const source = switchSource(key);
      if (source.disabled) return toast(source.disabled);
      if (!sourceKeys().includes(key) || !source.items.some((p) => p.id === id)) return toast(`${source.label} unavailable.`);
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
  const keys = sourceKeys();
  const byId = {};
  if (A.loadouts.length) {
    for (const key of keys) byId[key] = new Map(switchSource(key).items.map((p) => [p.id, p]));
  }
  const entries = A.loadouts.map((item) => {
    const { id, name } = item;
    return { ...loadoutInfo(item, byId), key: `loadout:${id}`, name, label: "Loadout", icon: "layers", edit: id,
      run: () => switchTo("loadout", id) };
  });
  if (loadoutsOnly) return entries;
  for (const key of keys) {
    const { label, items, id, disabled, icon } = switchSource(key);
    for (const { id: choice, name } of items) {
      entries.push({ key: `${key}:${choice}`, name: name || "Untitled", label, icon, active: choice === id, disabled, run: () => switchTo(key, choice) });
    }
  }
  for (const page of devices()) {
    for (const [tab, name] of PAGES[page].tabs) {
      const icon = page === "keyboard" ? "key" : page;
      const terms = { profiles: "DPI sensitivity polling rate buttons", keys: "bindings keymap", lighting: "brightness color", sound: "equalizer EQ", mic: "sidetone noise suppression test" };
      entries.push({ key: `${page}/${tab}`, name, icon, label: `Open ${page}`, search: `${PAGES[page].title()} ${terms[tab] || ""}`, run: () => go(page, tab) });
    }
  }
  // Keep the Profiles page first for "dpi", and offer the active profile's stages by value.
  const mouse = A.mouse && mcfg().profiles.find((p) => p.id === mcfg().active);
  if (mouse?.dpiStages?.length > 1) {
    const { id, name, dpiIndex } = mouse;
    mouse.dpiStages.forEach((dpi, stage) => entries.push({
      key: `dpi:${id}:${stage}`, name: `${dpi} DPI`, label: "Temporary DPI", icon: "mouse", active: stage === M.dpiStage,
      detail: `${name || "Untitled"} · Stage ${stage + 1}${stage === dpiIndex ? " · saved default" : ""}`,
      search: `mouse sensitivity ${dpi}dpi`, run: () => changeFields["quick-dpi"]({ dataset: { profile: id }, value: stage }),
    }));
  }
  if (A.mouse || A.keyboard) {
    for (const { id, name } of mcfg().macros) entries.push({ key: `macro:${id}`, name: name || "Untitled", label: "Edit macro", icon: "layers", run: () => {
      mv.macroId = id;
      go(A.mouse ? "mouse" : "keyboard", "macros");
    } });
  }
  entries.push({ key: "home", name: "Home", label: "Open", icon: "home", run: () => go("home") });
  const tags = { general: "updates devices startup shortcuts taskbar", appearance: "theme", backup: "import export files", diagnostics: "logs audio effects repair" };
  for (const [id, name] of SETTINGS_TABS) {
    entries.push({ key: `settings/${id}`, name, label: "Settings", icon: "gear", search: tags[id], run: () => go("settings", id) });
  }
  return entries;
}

const closePickerButton = `<button class="tbtn" data-act="picker-close" aria-label="Close">${icons.x}</button>`;
const quickResize = new ResizeObserver(() => renderQuickRows());

function clearQuick() {
  quickResize.disconnect();
  quick = null;
  matches = [];
}

function showPicker(mode, html) {
  clearQuick();
  picker.dataset.mode = mode;
  picker.innerHTML = html;
  if (!picker.open) picker.showModal();
}

function openSwitch(loadoutsOnly) {
  if (!A?.setupDone || switching || imp?.busy) return;
  if (recording || pendingTest || keyCapture || hotkeyCapture || kv.listening || drag || toneSlider || lightSlider || kv.painting) {
    return toast("Finish recording or editing first.");
  }
  showPicker(loadoutsOnly ? "loadouts" : "quick", `<header>
      <h2 id="picker-title">${loadoutsOnly ? "Loadouts" : "Quick switch"}</h2>
      <span id="quick-count" role="status"></span>${closePickerButton}
    </header>
    <input id="quick-search" class="field" autocomplete="off" spellcheck="false" autofocus
      role="combobox" aria-autocomplete="list" aria-expanded="true" aria-controls="quick-results" aria-label="Search"
      placeholder="${loadoutsOnly ? "Find a loadout" : "Find a profile, preset, loadout, DPI stage, macro or page"}" />
    <div id="quick-results" role="listbox" aria-label="Matches" tabindex="-1">
      <div id="quick-rows" style="--row-height:${QUICK_ROW}px"></div>
      <p class="hint" hidden>No matches. Try a different name.</p>
    </div>
    <footer><span title="Page Up and Page Down move by a page. Home and End jump to the first and last matches."><kbd>↑</kbd> <kbd>↓</kbd> Navigate</span>
      <span><kbd>Enter</kbd> Select</span><span><kbd>Esc</kbd> Close</span>
      ${loadoutsOnly ? `<button class="tbtn" data-act="save-loadout">${icons.plus}New</button>` : ""}</footer>`);
  quick = { loadoutsOnly, search: $("#quick-search"), results: $("#quick-results"), rows: $("#quick-rows"),
    snapshot: [], visible: new Map(), spare: new Map() };
  quick.search.addEventListener("input", () => refreshPicker(true));
  quick.results.addEventListener("scroll", () => renderQuickRows());
  quickResize.observe(quick.results);
  refreshPicker();
  quick.search.focus();
}

// State events can replace whole configs, while editors also change them in place.
// Compare just the values used here, never full keymaps, EQ bands or macro steps.
function quickCatalogChanged() {
  const { snapshot, loadoutsOnly } = quick;
  let i = 0, changed = false;
  function check(value) {
    if (snapshot[i] !== value) {
      snapshot[i] = value;
      changed = true;
    }
    i++;
  }
  function checkItems(items) {
    check(items.length);
    for (const item of items) {
      check(item.id);
      check(item.name);
    }
  }
  check(A.keyboard?.model);
  check(A.loadouts.length);
  for (const item of A.loadouts) {
    check(item.id);
    check(item.name);
    check(item.keyboard);
    check(item.mouse);
    check(item.keys);
    check(item.lighting);
    check(item.headset);
  }
  for (const key of sourceKeys()) {
    const source = switchSource(key);
    check(key);
    check(source.id);
    check(source.disabled);
    checkItems(source.items);
  }
  if (!loadoutsOnly && (A.mouse || A.keyboard)) checkItems(mcfg().macros);
  if (!loadoutsOnly && A.mouse) {
    const mouse = mcfg().profiles.find((p) => p.id === mcfg().active);
    check(M.dpiStage);
    check(mouse?.dpiIndex);
    for (const dpi of mouse?.dpiStages || []) check(dpi);
  }
  if (snapshot.length !== i) {
    snapshot.length = i;
    changed = true;
  }
  return changed;
}

function quickMatches(entries, query) {
  if (!query) return entries;
  const words = query.split(/\s+/);
  const prefix = [], other = [];
  for (const entry of entries) {
    entry.text ??= [entry.name, entry.label, entry.search, entry.detail].join(" ").toLowerCase();
    if (words.every((word) => entry.text.includes(word))) {
      (entry.text.startsWith(words[0]) ? prefix : other).push(entry);
    }
  }
  return prefix.concat(other);
}

function refreshPicker(typing = false) {
  if (!picker.open || !quick) return;
  const query = quick.search.value.trim().toLowerCase();
  // All state changes pass through render. A keystroke only needs to filter
  // the catalog already built when opening or refreshing the picker.
  const changed = !typing && quickCatalogChanged();
  const reset = query !== quick.query;
  if (!changed && !reset) return;
  const previous = !reset && matches[highlight]?.key;
  if (changed) quick.entries = quickEntries(quick.loadoutsOnly);
  quick.query = query;
  matches = quickMatches(quick.entries, query);
  const selected = previous ? matches.findIndex((item) => item.key === previous) : -1;
  highlight = reset ? 0 : selected >= 0 ? selected : clamp(highlight, 0, Math.max(0, matches.length - 1));
  if (reset && quick.results.scrollTop) quick.results.scrollTop = 0;
  if (quick.count !== matches.length) {
    quick.count = matches.length;
    $("#quick-count").textContent = `${quick.count.toLocaleString()} ${quick.count === 1 ? "match" : "matches"}`;
    quick.rows.style.height = `${quick.count * QUICK_ROW}px`;
    quick.rows.nextElementSibling.hidden = quick.count > 0;
  }
  renderQuickRows(false, reset);
}

function quickOption(item) {
  const detail = item.disabled || item.detail;
  const title = detail ? `${item.name} · ${detail}` : item.name;
  return `<button data-act="choose" role="option"
      tabindex="-1" ${item.disabled ? "disabled" : ""} ${item.active ? 'aria-current="true"' : ""}>
      ${icons[item.icon]}<span class="quick-name" title="${esc(title)}">${esc(item.name)}
      ${detail ? `<small>${esc(detail)}</small>` : ""}</span>
      ${item.active ? icons.check : ""}<span class="quick-label">${item.label}</span>
    </button>${item.edit ? `<button class="tbtn" data-act="edit-loadout" data-id="${esc(item.edit)}" aria-label="Edit ${esc(item.name)}">Edit</button>` : ""}`;
}

function renderQuickRows(reveal = false, reset = false) {
  if (!quick || !picker.open) return;
  const { results, rows, search, visible, spare } = quick;
  // Reading the newly sized list here forces a second layout per keystroke.
  // A new query always starts at the top. Reuse the last full viewport
  // until the ResizeObserver measures any change to the dialog.
  const full = matches.length * QUICK_ROW;
  const estimate = reset && quick.viewport;
  const height = estimate ? Math.min(full, estimate) : results.clientHeight;
  if (!estimate && height && height < full) quick.viewport = height;
  const top = highlight * QUICK_ROW;
  let scroll = reset ? 0 : results.scrollTop;
  // Follow a visible selection on resize or reorder, but leave wheel scrolling alone.
  if (!reset && (reveal || (quick.inView && (height !== quick.height || top !== quick.top)))) {
    scroll = clamp(scroll, top + QUICK_ROW - height, top);
    results.scrollTop = scroll;
  }
  quick.height = height;
  quick.top = top;
  quick.inView = top >= scroll && top + QUICK_ROW <= scroll + height;
  const start = Math.max(0, Math.floor(scroll / QUICK_ROW) - 3);
  const end = Math.min(matches.length, Math.ceil((scroll + height) / QUICK_ROW) + 3);
  // Keep the active descendant mounted when the wheel scrolls it out of view.
  const wanted = new Set();
  if (matches.length && highlight < start) wanted.add(highlight);
  for (let i = start; i < end; i++) wanted.add(i);
  if (matches.length && highlight >= end) wanted.add(highlight);

  // Keep overlapping rows in place. A few recently filtered rows let
  // backspace restore a match without parsing its markup all over again.
  for (const [i, row] of visible) {
    if (wanted.has(i) && row.item.key === matches[i].key) continue;
    row.node.remove();
    visible.delete(i);
    spare.set(row.item.key, row);
    if (spare.size > 32) spare.delete(spare.keys().next().value);
  }
  let next = rows.firstElementChild;
  for (const i of wanted) {
    const item = matches[i];
    let row = visible.get(i);
    if (!row) {
      row = spare.get(item.key);
      if (row) spare.delete(item.key);
      else {
        row = { node: document.createElement("div") };
        row.node.className = "quick-row";
      }
      rows.insertBefore(row.node, next);
      visible.set(i, row);
    }
    if (row.item !== item) {
      const html = quickOption(item);
      if (!row.item) row.node.innerHTML = html;
      else if (row.html !== html) {
        morph(row.node, html);
        row.position = null;
      }
      row.html = html;
      row.item = item;
    }
    const option = row.node.firstElementChild;
    if (row.position !== i) {
      row.position = i;
      row.node.style.top = `${i * QUICK_ROW}px`;
      option.id = `match-${i}`;
      option.dataset.i = i;
      option.setAttribute("aria-posinset", i + 1);
    }
    if (option.ariaSetSize !== String(matches.length)) option.ariaSetSize = matches.length;
    if (option.ariaSelected !== String(i === highlight)) {
      option.ariaSelected = i === highlight;
      if (option.nextElementSibling) option.nextElementSibling.tabIndex = i === highlight ? 0 : -1;
    }
    next = row.node.nextElementSibling;
  }
  const active = matches.length ? `match-${highlight}` : null;
  if (!active) search.removeAttribute("aria-activedescendant");
  else if (search.getAttribute("aria-activedescendant") !== active) search.setAttribute("aria-activedescendant", active);
}

function chooseMatch(i) {
  const entry = matches[i];
  if (!entry || entry.disabled) return;
  picker.close();
  entry.run();
}

function pickerKeydown(e) {
  if (e.isComposing) return;
  if (hotkeyCapture === "loadout") {
    captureHotkey(e);
    return;
  }
  if (e.target.id === "loadout-name" && e.key === "Enter") {
    e.preventDefault();
    $('[data-act="commit-loadout"]').click();
  }
  if (e.target.id !== "quick-search" || !matches.length) return;
  if (e.key === "Enter") {
    e.preventDefault();
    chooseMatch(highlight);
    return;
  }
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const page = Math.max(1, Math.floor(quick.height / QUICK_ROW));
  switch (e.key) {
    case "ArrowUp": highlight = (highlight + matches.length - 1) % matches.length; break;
    case "ArrowDown": highlight = (highlight + 1) % matches.length; break;
    case "Home": highlight = 0; break;
    case "End": highlight = matches.length - 1; break;
    case "PageUp": highlight = Math.max(0, highlight - page); break;
    case "PageDown": highlight = Math.min(matches.length - 1, highlight + page); break;
    default: return;
  }
  e.preventDefault();
  renderQuickRows(true);
}

function drawLoadoutShortcut() {
  const field = $("#loadout-shortcut");
  if (field) morph(field, hotkeyField("loadout", loadoutShortcut));
}

function shortcutConflict(chord, target = "loadout") {
  if (!chord) return "";
  const reserved = { "Ctrl+KeyK": "Quick switch", "Ctrl+KeyG": "Go to step", "Ctrl+KeyZ": "Undo",
    "Ctrl+Shift+KeyZ": "Redo", "Ctrl+KeyY": "Redo", "Ctrl+Shift+KeyY": "Redo", F11: "Full screen" };
  if (reserved[chord]) return reserved[chord];
  if (A.mouse && target !== "next" && mcfg().settings.nextProfileHotkey === chord) return "Next mouse profile";
  const nk = A.keyboard && isNk();
  if (nk && target !== "knext" && kcfg().nextProfileHotkey === chord) return "Next key profile";
  const ownerOf = (items, kind, current) =>
    items.find(o => o.hotkey === chord && (target !== kind || o.id !== current?.id));
  const owner = ownerOf(A.loadouts, "loadout", editing)
    || (A.mouse && ownerOf(mcfg().profiles, "profile", profile()))
    || (nk && ownerOf(kcfg().profiles, "kprofile", keyProfile()));
  return owner ? owner.name || "Untitled" : "";
}

function editLoadout(item) {
  editing = item;
  loadoutShortcut = item?.hotkey || null;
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
    ${choices.join("")}
    <div class="loadout-field"><span>Global shortcut</span><div id="loadout-shortcut">${hotkeyField("loadout", loadoutShortcut)}</div></div>
    <p id="loadout-error" role="alert" class="error"></p>
    <footer>${item ? `<button class="tbtn danger" data-act="remove-loadout">${icons.trash}Delete</button>` : ""}
      <button class="btn quiet" data-act="picker-close">Cancel</button>
      <button class="btn" data-act="commit-loadout">Save</button>
    </footer>`);
  $("#loadout-name").select();
}

async function saveLoadouts(loadouts, item) {
  const error = $("#loadout-error");
  const previous = editing;
  for (const el of picker.querySelectorAll("button")) el.disabled = true;
  try {
    await saveApp({ loadouts }, async () => {
      // A new profile can still be waiting on its first device save.
      const changed = (key) => item?.[key] && item[key] !== previous?.[key];
      const pending = [];
      if (changed("mouse")) pending.push(mouseSaver.flush());
      if (changed("keys") || changed("lighting")) pending.push(flushKeyboard());
      if (changed("headset")) pending.push(headsetSaver.flush());
      if (!(await Promise.all(pending)).every(Boolean)) {
        throw Error("Couldn't save the selected profile or preset. Try again.");
      }
    });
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
    const owner = shortcutConflict(loadoutShortcut);
    if (owner) return error.textContent = "That shortcut is already used by " + owner + ".";
    const item = { id: editing?.id || newId(), name, hotkey: loadoutShortcut };
    for (const el of picker.querySelectorAll("[data-choice]")) item[el.dataset.choice] = el.value || null;
    if (!sourceKeys().some((key) => item[key])) return error.textContent = "Choose at least one profile or preset.";
    item.keyboard = item.keys || item.lighting ? A.keyboard.model : null;
    saveLoadouts(editing ? A.loadouts.map((p) => p.id === item.id ? item : p) : [...A.loadouts, item], item);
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
picker.addEventListener("pointerdown", (e) => {
  if (hotkeyCapture === "loadout" && !e.target.closest("#loadout-shortcut")) setHotkeyCapture(null);
});
picker.addEventListener("click", (e) => {
  if (e.target !== picker) return;
  const rect = picker.getBoundingClientRect();
  if (e.clientX < rect.left || e.clientX > rect.right || e.clientY < rect.top || e.clientY > rect.bottom) picker.close();
});
picker.addEventListener("close", () => {
  if (hotkeyCapture === "loadout") setHotkeyCapture(null);
  if (picker.open) return;
  clearQuick();
  editing = null;
  picker.replaceChildren();
});
