"""Exercise the real window against ui-mock.js in headless Edge. Requires Python Playwright."""
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
UI = HERE.parent / "app" / "ui"
errors = []


def window(browser, query=""):
    page = browser.new_page(viewport={"width": 1000, "height": 660}, reduced_motion="reduce")
    page.set_default_timeout(6000)
    page.on("pageerror", lambda error: errors.append(str(error)))

    def resource(route):
        url = urlsplit(route.request.url)
        path = (UI / url.path.lstrip("/")).resolve()
        if url.hostname == "kit.test" and path.is_relative_to(UI) and path.is_file():
            route.fulfill(path=path)
        else:
            route.abort()

    page.route("**/*", resource)
    page.add_init_script((HERE / "ui-mock.js").read_text(encoding="utf-8") + """
      const mockInvoke = window.__TAURI__.core.invoke;
      window.__TAURI__.core.invoke = async (cmd, args) => {
        if (window.beforeCommand) await window.beforeCommand(cmd);
        return mockInvoke(cmd, args);
      };
      const mockWindow = window.__TAURI__.window.getCurrentWindow();
      mockWindow.onCloseRequested = (handler) => { window.closeRequest = handler; };
      window.__TAURI__.window.getCurrentWindow = () => mockWindow;
    """)
    page.goto("https://kit.test/index.html?" + query)
    page.wait_for_selector(".page")
    return page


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


def saves(page):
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
    page.click('[data-act="settings-cancel"]')
    page.click('#tabs [data-tab="diagnostics"]')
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
        home(nk)
        sound(nk)
        macros(nk)
        saves(nk)
        navigation(nk)
        nk.close()
        tkl = window(browser, "kb=proxtkl&color=black")
        lighting(tkl)
        navigation(tkl)
        tkl.close()
        browser.close()
    assert not errors, errors
    print("UI smoke checks passed")
