"""Run the bundled UI with mock devices and no external requests."""
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
UI = HERE.parent / "app" / "ui"
errors = []


def window(browser, query="", ui=UI):
    ui = ui.resolve()
    page = browser.new_page(viewport={"width": 1000, "height": 660}, reduced_motion="reduce")
    page.set_default_timeout(15000)
    page.on("pageerror", lambda error: errors.append(str(error)))

    def resource(route):
        url = urlsplit(route.request.url)
        path = (ui / url.path.lstrip("/")).resolve()
        if url.hostname == "kit.test" and path.is_relative_to(ui) and path.is_file():
            route.fulfill(path=path)
        else:
            route.abort()

    page.route("**/*", resource)
    # When comparing revisions, use each one's command response formats.
    mock = ui.parent.parent / "scripts" / "ui-mock.js"
    if not mock.is_file():
        mock = HERE / "ui-mock.js"
    page.add_init_script(mock.read_text(encoding="utf-8") + """
      const mockInvoke = window.__TAURI__.core.invoke;
      window.__TAURI__.core.invoke = async (cmd, args) => {
        if (window.beforeCommand) await window.beforeCommand(cmd, args);
        return mockInvoke(cmd, args);
      };
      const mockListen = window.__TAURI__.event.listen;
      const listeners = new Map();
      window.__TAURI__.event.listen = async (name, handler) => {
        listeners.set(name, handler);
        return mockListen(name, handler);
      };
      window.deviceEvent = (name, payload) => listeners.get(name)({payload});
      const mockWindow = window.__TAURI__.window.getCurrentWindow();
      mockWindow.onCloseRequested = (handler) => { window.closeRequest = handler; };
      window.__TAURI__.window.getCurrentWindow = () => mockWindow;
    """)
    page.goto("https://kit.test/index.html?" + query)
    try:
        page.wait_for_selector(".page")
    except Exception:
        if errors:
            raise AssertionError(errors) from None
        raise
    return page
