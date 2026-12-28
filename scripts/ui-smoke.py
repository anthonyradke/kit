"""Exercise the real window against ui-mock.js in headless Edge. Requires Python Playwright."""
from playwright.sync_api import sync_playwright

from ui_harness import errors, window


def device_updates(page):
    # A battery event can arrive while another device's initial read is in flight.
    page.add_init_script("""window.beforeCommand = async cmd => {
      if (cmd !== 'keyboard_state') return;
      const {device} = await window.__TAURI__.core.invoke('mouse_state');
      window.deviceEvent('mouse', {...device, battery:41});
    }""")
    page.reload()
    page.wait_for_function("""document.querySelector('#rail [data-page="mouse"] .ri-bat')?.textContent === '41%'""")
    assert page.evaluate("""async () => {
      delete window.beforeCommand;
      const full = render, rail = renderRail;
      let pages, rails;
      const burst = async last => {
        pages = rails = 0;
        for (let i = 0; i < 100; i++) deviceEvent('mouse', {...M.device, battery:(i + last + 1) % 100});
        await new Promise(requestAnimationFrame);
        return $('#rail [data-page="mouse"] .ri-bat').textContent === last + '%' && rails === 1;
      };
      try {
        render = () => { pages++; full(); };
        renderRail = () => { rails++; rail(); };
        if (!await burst(56) || pages !== 1) return false;
        go('mouse', 'macros');
        const input = $('[data-field="step-ms"]');
        input.focus();
        return await burst(72) && pages === 0 && document.activeElement === input;
      } finally {
        render = full;
        renderRail = rail;
        go('home');
      }
    }""")


def home(page):
    assert page.locator(".dev").count() == 3
    assert page.evaluate("$('.home').scrollHeight <= $('.home').clientHeight")
    page.select_option('[data-field="quick-dpi"]', "2")
    page.wait_for_function("M.device.dpi === 1600")
    assert page.evaluate("profile().dpiIndex") == 1

    # Keep a named combination, switch single devices and recall the combination.
    page.click('[data-act="save-loadout"]')
    page.fill("#loadout-name", "Desk & music")
    page.select_option('[data-choice="keys"]', "p2")
    page.select_option('[data-choice="lighting"]', "l1")
    page.select_option('[data-choice="headset"]', "h2")
    page.click('[data-act="commit-loadout"]')
    page.select_option('[data-source="mouse"]', "p3")
    page.wait_for_function("M.device.rate === 500")
    page.click('[data-act="loadouts"]')
    page.click('[data-act="choose"]')
    page.wait_for_function("matchesLoadout(A.loadouts[0])")
    assert page.evaluate("[mv.profileId, kv.profileId, lightPreset().id, preset().id]") == ["p1", "p2", "l1", "h2"]
    page.evaluate("kst().restore = 9; render()")
    assert page.locator('[data-source="keys"]').is_disabled()
    page.evaluate("kst().restore = null; render()")

    # A tray change should update a focused control.
    page.click('.home [data-field="denoise"] + span')
    page.evaluate("""async () => {
      await flushSaves();
      const next = structuredClone(H);
      next.config.mic.denoise = true;
      onHeadsetState(next);
      render();
    }""")
    assert page.is_checked('.home [data-field="denoise"]')

    page.keyboard.press("Control+k")
    page.fill("#quick-search", "Valheim mouse")
    page.keyboard.press("Enter")
    page.wait_for_function("mcfg().active === 'p2'")
    assert page.evaluate("mv.profileId") == "p2"
    page.click('[data-act="loadouts"]')
    page.click('[data-act="edit-loadout"]')
    page.fill("#loadout-name", "Desk")
    page.click('[data-act="commit-loadout"]')
    assert page.evaluate("A.loadouts[0].name") == "Desk"
    page.evaluate("window.savedEQ = hcfg().presets.pop(); render()")
    page.click('[data-act="loadouts"]')
    assert page.is_disabled('[data-act="choose"]')
    page.evaluate("hcfg().presets = [...hcfg().presets, window.savedEQ]; render()")
    page.click('[data-act="edit-loadout"]')
    page.click('[data-act="remove-loadout"]')
    page.click('[data-act="remove-loadout"]')
    assert page.evaluate("A.loadouts.length") == 0

    # A partial loadout keeps unspecified devices and an unchanged mouse's temporary DPI.
    page.select_option('[data-field="quick-dpi"]', "1")
    page.click('[data-act="save-loadout"]')
    page.fill("#loadout-name", "Evening")
    page.select_option('[data-choice="keys"]', "")
    page.select_option('[data-choice="lighting"]', "l0")
    page.select_option('[data-choice="headset"]', "")
    page.press("#loadout-name", "Enter")
    page.keyboard.press("Control+k")
    page.fill("#quick-search", "Evening")
    page.keyboard.press("Enter")
    page.wait_for_function("lightPreset().id === 'l0'")
    assert page.evaluate("[M.dpiStage, kcfg().activeProfile, preset().id]") == [1, "p2", "h2"]


def loadout_writes(page):
    # A loadout cannot be committed ahead of a new profile. Keep the choice
    # on a failed save, then make a simultaneous tray quit wait for both files.
    page.evaluate("""() => {
      go('home');
      mcfg().profiles.push({...structuredClone(profile()), id:'pending', name:'Pending profile'});
      mouseSaver.save(60000);
      window.writes = [];
      window.beforeCommand = cmd => {
        writes.push(cmd);
        if (cmd === 'mouse_save') throw Error('Disk full');
      };
    }""")
    page.click('[data-act="save-loadout"]')
    page.fill("#loadout-name", "Waiting for profile")
    page.select_option('[data-choice="mouse"]', "pending")
    page.click('[data-act="commit-loadout"]')
    page.wait_for_function("document.querySelector('#loadout-error')?.textContent.length")
    assert page.evaluate("""async () => {
      if (!picker.open || !mouseSaver.unsaved() || writes.includes('app_save') ||
          $('[data-choice="mouse"]').value !== 'pending' || A.loadouts.some(l => l.mouse === 'pending')) return false;
      let resume;
      writes.length = 0;
      window.beforeCommand = cmd => {
        if (['mouse_save', 'app_save', 'quit'].includes(cmd)) writes.push(cmd);
        if (cmd === 'mouse_save') return new Promise(r => { resume = r; });
      };
      $('[data-act="commit-loadout"]').click();
      const quit = deviceEvent('tray-action', 'quit');
      await new Promise(r => setTimeout(r, 0));
      if (!resume || writes.join(',') !== 'mouse_save') return false;
      resume();
      await quit;
      delete window.beforeCommand;
      return writes.join(',') === 'mouse_save,app_save,quit' && !mouseSaver.unsaved()
        && A.loadouts.some(l => l.mouse === 'pending');
    }""")


def quick_switch(page):
    page.evaluate("go('home')")
    # A global hotkey would otherwise take the editor's jump shortcut away.
    assert page.evaluate("""() => {
      const existing = () => [profile().hotkey, mcfg().settings.nextProfileHotkey,
        keyProfile().hotkey, kcfg().nextProfileHotkey].join();
      const before = existing();
      for (const target of ['profile', 'next', 'kprofile', 'knext']) {
        setHotkeyCapture(target);
        captureHotkey(new KeyboardEvent('keydown', {key:'g', code:'KeyG', ctrlKey:true}));
        if (hotkeyCapture || existing() !== before || !$('#toast').innerText.includes('Go to step')) return false;
      }
      return true;
    }""")
    page.click('[data-act="save-loadout"]')
    page.fill("#loadout-name", "Studio")
    shortcut = page.locator('#loadout-shortcut [data-act="hotkey-set"]')
    shortcut.click()
    page.keyboard.press("Escape")
    assert page.evaluate("picker.open && !hotkeyCapture")
    shortcut.click()
    page.keyboard.press("Control+Alt+F2")
    page.click('[data-act="commit-loadout"]')
    assert "Valheim" in page.inner_text("#loadout-error")
    shortcut.click()
    page.keyboard.press("Control+k")
    assert "Quick switch" in page.inner_text("#loadout-error")
    shortcut.click()
    page.keyboard.press("Control+Shift+F8")
    assert page.evaluate("picker.scrollWidth <= picker.clientWidth && picker.scrollHeight <= picker.clientHeight")
    page.click('[data-act="commit-loadout"]')
    page.wait_for_function("A.loadouts.some(l => l.name === 'Studio' && l.hotkey === 'Ctrl+Shift+F8')")
    page.click('[data-act="loadouts"]')
    page.fill("#quick-search", "Studio")
    page.click('[data-act="edit-loadout"]')
    assert "F8" in shortcut.inner_text()
    page.click('#loadout-shortcut [data-act="hotkey-clear"]')
    page.click('[data-act="commit-loadout"]')
    page.wait_for_function("A.loadouts.some(l => l.name === 'Studio' && !l.hotkey)")

    page.keyboard.press("Control+k")
    page.fill("#quick-search", "lighting vanilla")
    page.wait_for_selector('#quick-results [data-act="choose"]:enabled')
    page.evaluate("deviceEvent('keyboard', {...kst(), restore:9})")
    page.wait_for_selector('#quick-results [data-act="choose"]:disabled')
    page.evaluate("deviceEvent('keyboard', {...kst(), restore:null})")
    page.wait_for_selector('#quick-results [data-act="choose"]:enabled')
    page.fill("#quick-search", "800dpi")
    page.keyboard.press("Enter")
    page.wait_for_function("M.device.dpi === 800")
    page.evaluate("""() => {
      window.originalMacros = mcfg().macros;
      mcfg().macros = Array.from({length: 1000}, (_, i) =>
        ({id: 'x' + i, name: 'Recording ' + i, steps: [], repeat: 1, mode: 'once'}));
      openSwitch(false);
    }""")
    page.fill("#quick-search", "recording")
    assert 1 < page.locator(".quick-row").count() < 30
    assert page.evaluate("matches.length") == 1000
    search_top = page.evaluate("picker.offsetTop + $('#quick-search').offsetTop")
    page.keyboard.press("End")
    assert page.locator("#match-999").get_attribute("aria-selected") == "true"
    assert page.locator("#match-999").get_attribute("aria-setsize") == "1000"
    page.keyboard.press("PageUp")
    assert page.evaluate("970 < highlight && highlight < 999")
    page.keyboard.press("PageDown")
    assert page.evaluate("highlight") == 999
    page.keyboard.press("Home")
    page.keyboard.press("ArrowUp")
    assert page.evaluate("highlight") == 999
    page.evaluate("$('#quick-results').scrollTop = 0")
    page.wait_for_selector("#match-0")
    assert page.evaluate("$('#quick-search').getAttribute('aria-activedescendant')") == "match-999"
    page.fill("#quick-search", "absent")
    assert page.locator(".quick-row").count() == 0
    assert page.evaluate("picker.offsetTop + $('#quick-search').offsetTop") == search_top
    assert not page.locator("#quick-search").get_attribute("aria-activedescendant")
    page.fill("#quick-search", "recording 999")
    assert page.evaluate("picker.offsetTop + $('#quick-search').offsetTop") == search_top
    page.keyboard.press("Enter")
    assert page.evaluate("currentMacro().id") == "x999"
    assert 1 < page.locator(".mrow").count() < 30
    assert page.evaluate("""() => {
      const list = $('.macro-scroll').getBoundingClientRect();
      const row = $('.mrow.sel').getBoundingClientRect();
      return row.top >= list.top && row.bottom <= list.bottom + 1;
    }""")
    page.evaluate("$('.macro-scroll').scrollTop = 0")
    page.wait_for_selector('.mrow[data-id="x0"]')
    page.evaluate("render()")
    assert page.evaluate("$('.macro-scroll').scrollTop") == 0
    page.click('.mrow[data-id="x2"]')
    assert page.evaluate("currentMacro().id") == "x2"
    page.evaluate("$('.macro-scroll').scrollTop = $('.macro-scroll').scrollHeight")
    page.click('.mrow[data-id="x998"]')
    assert page.evaluate("currentMacro().name") == "Recording 998"
    page.evaluate("mcfg().macros = window.originalMacros; delete window.originalMacros; go('home')")


def sound(page):
    page.evaluate("go('headset', 'sound')")
    page.select_option('[data-field="compare"]', "h1")
    page.wait_for_selector(".eq-reference")
    assert page.evaluate("preset().id") == "h2"
    page.locator(".eq-svg").hover()
    assert "Hz" in page.inner_text("#eq-position")
    gain = page.locator('[data-field="band-gain"]')
    gain.fill("5.5")
    gain.press("Enter")
    assert page.evaluate("band().gain") == 5.5
    page.keyboard.press("Control+z")
    assert page.evaluate("band().gain") == 3
    page.keyboard.press("Control+Shift+z")
    assert page.evaluate("band().gain") == 5.5
    # Move a real band, wait for a preview frame, then release and undo it.
    before = page.evaluate("[band().freq, band().gain]")
    dot = page.locator(".eq-node.sel .dot").bounding_box()
    page.mouse.move(dot["x"] + dot["width"] / 2, dot["y"] + dot["height"] / 2)
    page.mouse.down()
    page.mouse.move(dot["x"] + 36, dot["y"] + 23, steps=5)
    page.wait_for_function("drag?.changed && graphFrame === null")
    live = page.evaluate("$('.eq-curve').getAttribute('d')")
    page.mouse.up()
    assert page.evaluate("[band().freq, band().gain]") != before
    assert page.evaluate("$('.eq-curve').getAttribute('d')") == live
    page.keyboard.press("Control+z")
    assert page.evaluate("[band().freq, band().gain]") == before
    page.click('[data-act="preset"][data-id="h1"]')
    assert page.evaluate("band().gain") == 3
    assert page.is_disabled('[data-act="eq-undo"]')

    # Switching from the tray mid-drag must never edit the new preset.
    slider = page.locator('[data-field="tone-bass"]').bounding_box()
    page.mouse.move(slider["x"] + 20, slider["y"] + 12)
    page.mouse.down()
    page.keyboard.press("Control+k")
    assert not page.is_visible("#picker")
    page.evaluate("""async () => {
      const next = await invoke('activate_preset', {id: 'h2'});
      onHeadsetState(next);
      render();
    }""")
    page.mouse.move(slider["x"] + 110, slider["y"] + 12)
    page.mouse.up()
    assert page.evaluate("preset().tone.bass") == 0

    # Numeric edits should look exactly like a full render, including the
    # selected point, the reference line, pass filters and accessible labels.
    assert page.evaluate("""async () => {
      const snapshot = () => [
        ...Array.from(document.querySelectorAll('.eq-node'), n => n.getAttribute('transform')),
        ...Array.from(document.querySelectorAll('.eq-svg path'), n => n.getAttribute('d')),
        $('.band.sel').getAttribute('aria-label'), $('.band.sel').innerText,
        $('[data-act="preamp"][data-v="auto"]')?.textContent,
        $('[data-act="eq-undo"]').disabled, $('[data-act="eq-redo"]').disabled
      ];
      const p = preset(), original = structuredClone(p.bands);
      const reference = hv.compare;
      Object.assign(p.bands[1], {enabled:true, filter:'lowPass'});
      hv.band = 0;
      for (const ref of ['', 'h1']) {
        hv.compare = ref;
        render();
        for (const [field, value] of [['freq', '234.6'], ['gain', '-4.4'], ['q', '0.5521']]) {
          const input = document.querySelector('[data-field="band-' + field + '"]');
          input.value = ref ? String(Number(value) * 2) : value;
          input.dispatchEvent(new Event('change', {bubbles:true}));
          if (Number(input.value) !== band()[field]) return false;
          const updated = snapshot();
          render();
          if (JSON.stringify(updated) !== JSON.stringify(snapshot())) return false;
        }
      }
      p.bands = original;
      hv.compare = reference;
      eqHistory.clear(p.id);
      render();
      return await headsetSaver.flush();
    }""")

    # Compare the cached sum to a fresh sweep, including live in-place changes.
    assert page.evaluate("""() => {
      const p = structuredClone(preset());
      const b = p.bands[0];
      Object.assign(b, {enabled:true, filter:'peaking', freq:117, gain:10, q:10});
      for (const shape of ['peaking', 'lowPass', 'highPass', 'lowShelf', 'highShelf']) {
        b.filter = shape;
        const coefficients = p.bands.filter(v => v.enabled).map(coeffs);
        let expected = 0;
        for (let i = 0; i <= 2000; i++) {
          const phase = eqPhase(20 * Math.pow(1000, i / 2000));
          expected = Math.max(expected, coefficients.reduce((v,c) => v + bandDb(c, phase), 0));
        }
        if (Math.abs(maxBoost(p) - expected) > 1e-8) return false;
        if (eqResponse(p) !== eqResponse(structuredClone(p))) return false;
      }
      const previous = curvePreview(p);
      p.tone.bass = 9;
      return previous !== curvePreview(p);
    }""")


def macros(page):
    page.evaluate("go('mouse', 'macros')")
    original = page.evaluate("currentMacro().steps")
    page.click('[data-act="macro-duplicate"]')
    page.click('[data-act="delays-clear"]')
    assert page.locator(".step.delay").count() == 0
    page.click('[data-act="macro-undo"]')
    page.click('[data-act="rec-start"]')
    page.click('[data-act="rec-stop"]')
    page.wait_for_selector(".rec-bar", state="hidden")
    assert page.evaluate("currentMacro().steps") == original
    assert page.evaluate("mcfg().macros[0].steps") == original

    # The tray can cancel even while the Test button waits for the latest edit.
    assert page.evaluate("""async () => {
      await flushSaves();
      let release;
      const calls = [];
      window.beforeCommand = cmd => {
        calls.push(cmd);
        if (cmd === 'mouse_save') return new Promise(resolve => {release = resolve});
      };
      mouseSaver.save();
      const clicked = testMacro($('[data-act="macro-test"]'));
      deviceEvent('stop-macros', null);
      release();
      await clicked;
      delete window.beforeCommand;
      return pendingTest === null && calls.join(',') === 'mouse_save';
    }""")
    page.click('[data-act="macro-test"]')
    assert "Cancel test" in page.inner_text('[data-act="macro-test"]')
    page.click('[data-act="macro-test"]')
    assert page.evaluate("pendingTest === null")


def long_recording(page):
    # Jump, scroll and edit the original step indices, including the last page.
    page.evaluate("""() => {
      go('mouse', 'macros');
      const macro = currentMacro();
      macro.steps = Array.from({length: 2000}, (_, i) => i % 2
        ? { type: 'delay', ms: 25 }
        : { type: 'key', key: { name: 'A', vk: 65, scan: 30, ext: false }, down: i % 4 === 0 });
      macroHistory.clear(macro.id);
      render();
    }""")
    assert 1 < page.locator(".step").count() < 50
    assert page.inner_text('[data-cell="len"] .val') == "25 s"
    page.keyboard.press("Control+g")
    assert page.evaluate("document.activeElement.id") == "step-jump"
    page.fill("#step-jump", "1500")
    page.keyboard.press("Enter")
    page.wait_for_selector('.step[data-key="1499"]')
    assert page.evaluate("document.activeElement.dataset.key") == "1499"
    delay = page.locator('[data-field="step-ms"][data-i="1499"]')
    delay.fill("55")
    assert page.inner_text('[data-cell="len"] .val') == "25.03 s"
    assert page.inner_text('.step[data-key="1500"] .step-time') == "18.78 s"
    delay.press("Enter")
    page.click('[data-act="macro-undo"]')
    assert delay.input_value() == "25"
    page.click('[data-act="macro-redo"]')
    assert delay.input_value() == "55"
    page.click('[data-act="step-up"][data-i="1499"]')
    assert page.evaluate("currentMacro().steps[1498].ms") == 55
    page.click('[data-act="step-del"][data-i="1498"]')
    assert page.evaluate("currentMacro().steps.length") == 1999
    page.evaluate("$('.steps').scrollTop = 0")
    page.wait_for_selector('.step[data-key="0"]')
    page.click('[data-act="step-add-delay"]')
    assert page.is_disabled('[data-act="step-down"][data-i="1999"]')
    assert page.evaluate("""() => {
      const list = $('.steps').getBoundingClientRect();
      const row = $('.step[data-key="1999"]').getBoundingClientRect();
      return row.top >= list.top && row.bottom <= list.bottom + 1;
    }""")
    assert page.evaluate("currentMacro().steps[1999].ms") == 50
    page.click('[data-act="delays-clear"]')
    assert page.evaluate("currentMacro().steps.length") == 1000
    page.wait_for_selector('.step[data-key="999"]')
    assert page.locator(".step.delay").count() == 0
    page.click('[data-act="macro-undo"]')
    assert page.evaluate("currentMacro().steps.length") == 2000
    assert page.evaluate("flushSaves()")
    assert page.evaluate("""async () => {
        const saved = await invoke('mouse_state');
        return JSON.stringify(saved.config.macros) === JSON.stringify(mcfg().macros);
    }""")


def key_writes(page):
    # Change the selection twice while the slot and key writes are in flight.
    assert page.evaluate("""async () => {
      await flushSaves();
      go('keyboard', 'keys');
      const [a, b] = LAYOUT.nk65.keys;
      const pos = k => k.r * kst().cols + k.c;
      const old = structuredClone(K);
      let save, write;
      const sent = [];
      window.beforeCommand = (cmd,args) => {
        if (cmd === 'keyboard_save') return new Promise(r => { save = r; });
        if (cmd === 'keyboard_set_keys') {
          sent.push(args);
          if (!write) return new Promise(r => { write = r; });
        }
      };
      Object.assign(kv, {profileId:'p1', layer:0, key:a.id, macroMode:'kit'});
      bindMacroToKey('m1');
      const flushing = flushSaves();
      Object.assign(kv, {profileId:'p2', layer:1, key:b.id});
      save();
      await new Promise(r => setTimeout(r, 0));
      if (!write || sent[0].profile !== 'p1' || sent[0].keys[0][0] !== pos(a)) return false;
      setKeycode(5);
      deviceEvent('keyboard-state', old);
      const optimistic = kcfg().kitKeys[0] === 'm1' && kcfg().profiles[0].keymap[pos(a)] === F13 &&
        keyProfile().keymap[75 + pos(b)] === 5;
      write();
      if (!await flushing) return false;
      delete window.beforeCommand;
      const saved = (await invoke('keyboard_state')).config;
      return optimistic && saved.profiles[0].keymap[pos(a)] === F13 &&
        saved.profiles[1].keymap[75 + pos(b)] === 5 && sent.length === 2 && !pendingKeys.size;
    }""")
    assert page.evaluate("""async () => {
      window.beforeCommand = cmd => { if (cmd === 'keyboard_set_keys') throw Error('Disk full'); };
      setKeycode(6);
      let blocked = false;
      await closeRequest({preventDefault() {blocked = true}});
      if (!blocked || !picker.open || !pendingKeys.size) return false;
      picker.close();
      delete window.beforeCommand;
      return await flushSaves() && !pendingKeys.size;
    }""")


def keyboard_guards(page):
    assert page.evaluate("""async () => {
      go('keyboard','keys');
      const status = structuredClone(kst());
      const key = LAYOUT.nk65.keys[0];
      Object.assign(kv, {profileId:'p1', key:key.id, layer:0, macroMode:'kit'});
      const pos = key.r * status.cols + key.c;
      const listen = handlers['kc-listen'];
      const writes = [];
      window.beforeCommand = cmd => { if (cmd === 'keyboard_set_keys') writes.push(cmd); };
      listen();
      deviceEvent('keyboard', {...status, connected:false, rows:0, cols:0, layers:0, keymap:[]});
      document.dispatchEvent(new KeyboardEvent('keydown', {key:'z',code:'KeyZ',bubbles:true}));
      if (kv.listening || pendingKeys.size || writes.length) return false;
      deviceEvent('keyboard', status);
      listen();
      handlers.layer({dataset:{v:'1'}});
      if (kv.listening) return false;
      listen();
      handlers['kprofile-open']({dataset:{id:'p2'}});
      if (kv.listening) return false;
      Object.assign(kv, {profileId:'p1', layer:0});
      deviceEvent('keyboard', {...status,restore:9,error:'Waiting for macro memory'});
      await new Promise(requestAnimationFrame);
      setKeycode(8);
      if ($('[data-act="key-pick"]') || pendingKeys.size || writes.length) return false;
      if (!$('[data-act="nk-restore"]') || !$('[data-act="nk-restore-skip"]') ||
          !$('#main').innerText.includes('Waiting for macro memory')) return false;
      deviceEvent('keyboard', {...status,flashing:true,connected:false});
      await new Promise(requestAnimationFrame);
      if ($('[data-act="key-pick"]') || !$('#main').innerText.includes('QMK Toolbox')) return false;
      deviceEvent('keyboard', status);
      await new Promise(requestAnimationFrame);
      if (keyProfile().keymap[pos] !== F13 || kcfg().kitKeys[0] !== 'm1') return false;
      // A modified key can already use a function key without a kit binding.
      const code = F13 + 1;
      for (const [protocol, modTap] of [[9, 0x6000], [13, 0x2000]]) {
        deviceEvent('keyboard', {...status,protocol});
        keyProfile().keymap[pos] = modTap | 0x0100 | code;
        if (freeKitKeys().includes(1) || !keysWithCode(code).length || !codeInUse(code)) return false;
      }
      keyProfile().keymap[pos] = F13;
      deviceEvent('keyboard', status);
      if (!freeKitKeys().includes(1)) return false;

      // A failed removal must leave the original F13 binding in the file.
      window.beforeCommand = cmd => { if (cmd === 'keyboard_set_keys') throw Error('Disk full'); };
      setKeycode(8);
      if (await flushSaves()) return false;
      const before = (await invoke('keyboard_state')).config;
      if (before.kitKeys[0] !== 'm1' || before.profiles[0].keymap[pos] !== F13) return false;
      delete window.beforeCommand;
      if (!await flushSaves()) return false;
      const after = (await invoke('keyboard_state')).config;
      return !after.kitKeys[0] && after.profiles[0].keymap[pos] === 8;
    }""")
    # The focused name belongs to the old profile even if a global shortcut
    # switches the active profile and the editor follows it.
    assert page.evaluate("""async () => {
      kv.profileId = null;
      render();
      const field = $('[data-field="kprofile-name"]');
      field.focus();
      const next = structuredClone(K);
      const target = next.config.profiles.find(p=>p.id!==next.config.activeProfile);
      next.config.activeProfile = target.id;
      deviceEvent('keyboard-state', next);
      const ok = !field.isConnected && $('[data-field="kprofile-name"]').value===target.name;
      deviceEvent('keyboard-state', await invoke('keyboard_state'));
      return ok;
    }""")


def saves(page):
    # A tray EQ change cannot throw away an unsaved mic toggle. A deliberate
    # tray mic change does win, even during an unrelated pending save.
    assert page.evaluate("""async () => {
      await flushSaves();
      const original = hcfg().mic.denoise;
      const next = structuredClone(H);
      next.config.active = next.config.presets.find(p => p.id !== hcfg().active).id;
      window.beforeCommand = cmd => { if (cmd === 'headset_save') throw Error('Disk full'); };
      changeFields.denoise({checked: !original});
      if (await headsetSaver.flush()) return false;
      deviceEvent('headset-state', next);
      if (hcfg().mic.denoise === original || hcfg().active !== next.config.active) return false;
      delete window.beforeCommand;
      if (!await headsetSaver.flush() || (await invoke('headset_state')).config.mic.denoise === original) return false;
      headsetSaver.save();
      deviceEvent('noise-suppression', original);
      return await headsetSaver.flush() && (await invoke('headset_state')).config.mic.denoise === original;
    }""")
    # Pause a write, edit the same device again and immediately close or switch.
    assert page.evaluate("""async () => {
      let unblock;
      const gate = new Promise(resolve => { unblock = resolve });
      const events = [];
      window.beforeCommand = (cmd) => {
        if (cmd === 'keyboard_save') {
          events.push('write');
          return gate;
        }
      };
      const test = makeSaver('keyboard_save', kcfg, () => events.push('saved'));
      test.save();
      const first = test.flush();
      test.save();
      const second = test.flush().then(() => events.push('done'));
      await new Promise(resolve => setTimeout(resolve, 10));
      if (events.join(',') !== 'write') return 'overlap';
      unblock();
      await Promise.all([first, second]);
      delete window.beforeCommand;
      return events.join(',');
    }""") == "write,saved,write,saved,done"
    # A failed write keeps the window open. A later successful write permits close.
    assert page.evaluate("""async () => {
      await flushSaves();
      let blocks = 0;
      const event = {preventDefault() { blocks++; }};
      window.beforeCommand = cmd => { if (cmd === 'mouse_save') throw Error('Disk full'); };
      mouseSaver.save();
      await closeRequest(event);
      if (!picker.open || !mouseSaver.unsaved()) return false;
      picker.close();
      delete window.beforeCommand;
      await closeRequest(event);
      return !mouseSaver.unsaved() && blocks === 1;
    }""")


def tray_actions(page):
    # Tray Quit cannot outrun an app setting, a loadout or a device save.
    assert page.evaluate("""async () => {
      await flushSaves();
      const events = [];
      let resume;
      window.beforeCommand = cmd => {
        events.push(cmd);
        if (cmd === 'app_save' && !resume) return new Promise(r => { resume = r; });
      };
      const first = saveApp({hideTaskbarBattery:true});
      const second = saveApp({loadouts:A.loadouts});
      mouseSaver.save();
      const quitting = deviceEvent('tray-action', 'quit');
      if (events.join(',') !== 'app_save') return false;
      resume();
      await Promise.all([first, second, quitting]);
      delete window.beforeCommand;
      return A.hideTaskbarBattery && events.join(',') === 'app_save,app_save,mouse_save,quit';
    }""")
    # Keep the window open on error and allow a retry after the drive recovers.
    assert page.evaluate("""async () => {
      const entries = [];
      window.beforeCommand = cmd => {
        if (cmd === 'headset_save') throw Error('Disk full');
        if (cmd === 'install_update' || cmd === 'quit') entries.push(cmd);
      };
      headsetSaver.save();
      await deviceEvent('tray-action', 'update');
      if (!picker.open || entries.length || !headsetSaver.unsaved()) return false;
      picker.close();
      window.beforeCommand = cmd => entries.push(cmd);
      await deviceEvent('tray-action', 'update');
      delete window.beforeCommand;
      return entries.join(',') === 'headset_save,install_update' && !headsetSaver.unsaved();
    }""")
    # A slow download and a freshly opened editor must both prevent new edits.
    assert page.evaluate("""async () => {
      let finish;
      window.beforeCommand = cmd => {
        if (cmd === 'install_update') return new Promise(r=>{ finish = r; });
      };
      const update = deviceEvent('tray-action', 'update');
      await new Promise(r=>setTimeout(r,0));
      if (!finish || !$('.shell').inert || $('#installing').hidden) return false;
      finish();
      await update;
      delete window.beforeCommand;
      if ($('.shell').inert || !$('#installing').hidden) return false;
      deviceEvent('update', {...upd, progress:45});
      if (!$('.shell').inert || $('#install-progress').value !== 45 ||
          getComputedStyle($('.quick-open')).display !== 'none') return false;
      deviceEvent('update', {...upd, progress:null, error:'Download failed'});
      return !$('.shell').inert && $('#installing').hidden;
    }""")


def navigation(page):
    before = page.evaluate("A.loadouts")
    for theme in ["light", "dark", "field", "blueprint", "phosphor", "graphite"]:
        page.evaluate("t => { document.documentElement.dataset.theme = t; go('home') }", theme)
        assert page.evaluate("$('.home').scrollHeight <= $('.home').clientHeight")
    page.keyboard.press("Control+k")
    page.fill("#quick-search", "theme")
    page.keyboard.press("Enter")
    page.click('[data-act="set-theme"][data-id="blueprint"]')
    assert page.evaluate("localStorage.getItem('kit.theme')") == "blueprint"
    page.click('#tabs [data-tab="backup"]')
    page.click('[data-act="settings-open"]')
    if page.evaluate("imp.info.keyboard.model === 'nk65' && imp.keyboard"):
        page.evaluate("imp.info.keyboard.canAddKeymaps = false; render()")
        assert "skip the key profiles" in page.inner_text("#main")
        page.click('[data-field="import-part"][data-part="keyboard"] + span')
        assert "skip the key profiles" not in page.inner_text("#main")
    page.click('[data-act="settings-cancel"]')
    page.click('#tabs [data-tab="diagnostics"]')
    page.evaluate("deviceEvent('audio-write-error', 'Could not apply EQ')")
    assert "Could not apply EQ" in page.inner_text("#main")
    page.evaluate("deviceEvent('audio-write-error', null)")
    assert "Could not apply EQ" not in page.inner_text("#main")
    page.click('[data-act="show-log"]')
    page.wait_for_selector(".logbox")
    page.click('#tabs [data-tab="general"]')
    page.click('[data-act="setup-again"]')
    page.wait_for_selector('[data-act="setup-detect"]:enabled')
    page.click('[data-act="setup-next"]')
    page.click('[data-act="setup-next"]')
    page.click('[data-act="setup-finish"]')
    page.wait_for_selector(".home")
    assert page.evaluate("A.loadouts") == before


def lighting_preview(page, simulated):
    page.evaluate("go('keyboard', 'lighting')")
    page.click('[data-act="light-preset"][data-id="l2"]')
    kind = "simulated" if simulated else "css-fx"
    page.wait_for_selector(".led-preview.moving." + kind, state="attached")
    assert page.evaluate("!simTimer && !simFrame")
    page.emulate_media(reduced_motion="no-preference")
    moving = "simTimer !== 0" if simulated else "$('.led-preview').style.getPropertyValue('--fx-play') === 'running'"
    page.wait_for_function(moving)
    page.click('[data-act="light-pause"]')
    assert not page.evaluate(moving)
    assert page.evaluate("!simTimer && !simFrame")
    page.click('[data-act="light-pause"]')
    assert page.evaluate(moving)
    # Several events in one refresh send the latest preview, once. Releasing
    # before the next refresh must save without a late preview on the board.
    assert page.evaluate("""async () => {
      await flushSaves();
      const sent = [];
      window.beforeCommand = (cmd,args) => {
        if (cmd === 'preview_lighting') sent.push(args.preset.brightness);
      };
      const slider = $('[data-field="light-bright"]');
      function input(v) {
        slider.value = String(v);
        slider.dispatchEvent(new Event('input', {bubbles:true}));
      }
      for (let i = 10; i <= 40; i++) input(i);
      await new Promise(requestAnimationFrame);
      input(70);
      slider.dispatchEvent(new Event('change', {bubbles:true}));
      await new Promise(requestAnimationFrame);
      const ok = await flushSaves();
      delete window.beforeCommand;
      const {config} = await invoke('keyboard_state');
      return ok && sent.join(',') === '40' &&
        config.presets.find(p => p.id === 'l2').brightness === 70;
    }""")
    page.emulate_media(reduced_motion="reduce")
    page.wait_for_function(f"!({moving}) && !simTimer && !simFrame")
    page.evaluate("go('home')")


def late_capture(page):
    assert page.evaluate("""async () => {
      go('keyboard', 'keys');
      let unblock;
      const commands = [];
      window.beforeCommand = cmd => {
        commands.push(cmd);
        if (cmd === 'pause_hotkeys') return new Promise(r => { unblock = r; });
      };
      const pending = captureCombo('kbkey', () => commands.push('changed'));
      go('home');
      unblock();
      await pending;
      delete window.beforeCommand;
      return !keyCapture && commands.join(',') === 'pause_hotkeys,resume_hotkeys';
    }""")


def lighting(page):
    page.evaluate("go('keyboard', 'lighting')")
    old = page.evaluate("lightPreset().keys")
    page.click('[data-act="paint-clear"]')
    assert page.evaluate("lightPreset().keys") == {}
    page.click('[data-act="light-undo"]')
    assert page.evaluate("lightPreset().keys") == old
    page.click('[data-act="light-redo"]')
    assert page.evaluate("lightPreset().keys") == {}
    page.click(".paintable [data-k]:not([tabindex]) >> nth=0")
    assert page.evaluate("Object.keys(lightPreset().keys).length") == 1
    page.click('[data-act="light-undo"]')
    assert page.evaluate("lightPreset().keys") == {}


if __name__ == "__main__":
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="msedge")
        nk = window(browser)
        device_updates(nk)
        home(nk)
        quick_switch(nk)
        sound(nk)
        macros(nk)
        key_writes(nk)
        keyboard_guards(nk)
        saves(nk)
        tray_actions(nk)
        lighting_preview(nk, False)
        navigation(nk)
        long_recording(nk)
        nk.close()
        custom = window(browser, "fw=kit")
        lighting_preview(custom, True)
        loadout_writes(custom)
        custom.close()
        tkl = window(browser, "kb=proxtkl&color=black")
        lighting(tkl)
        late_capture(tkl)
        navigation(tkl)
        tkl.close()
        assert not errors, errors
        print("UI smoke checks passed", flush=True)
        browser.close()
