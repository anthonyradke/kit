"""Measure synchronous UI work through layout. Compare two UI folders in one Edge process."""
import argparse
from pathlib import Path
from statistics import median

from playwright.sync_api import sync_playwright

from ui_harness import UI, errors, window


def benchmark(page, samples):
    # Measure the final geometry on both revisions. Even a 1 ms transition
    # keeps the old height for an entire synchronous batch of input events.
    page.add_style_tag(content=":root *, :root *::before, :root *::after { transition: none !important; animation: none !important; }")
    return page.evaluate("""async samples => {
      await document.fonts.ready;
      const results = {};
      const measure = (label, run, prepare = () => {}, verify = () => {}) => {
        const times = [];
        for (let i = -3; i < samples; ++i) {
          prepare(i);
          void document.body.offsetHeight;
          const start = performance.now();
          run(i);
          void document.body.offsetHeight;
          if (i >= 0) times.push(performance.now() - start);
          verify(i);
        }
        results[label] = times;
      };

      // Keep the ordinary page changes in the report alongside the large fixtures.
      for (const [page, tab, label] of [
        ['mouse', 'profiles', 'Mouse profiles'],
        ['keyboard', 'keys', 'Keyboard keys'],
        ['keyboard', 'lighting', 'Keyboard lighting'],
        ['headset', 'sound', 'Headset sound'],
        ['settings', 'diagnostics', 'Diagnostics'],
      ]) {
        measure('Home to ' + label, () => go(page, tab), () => go('home'));
        if (view.page !== page || view[page] !== tab || !$('#main .page')) throw Error('Missing ' + label);
      }

      for (const count of [20, 2000]) {
        const m = mcfg().macros[0];
        m.steps = Array.from({length: count}, (_, i) => i % 2
          ? {type: 'delay', ms: 25}
          : {type: 'key', key: {name: 'A', scan: 30, ext: false, vk: 65}, down: i % 4 === 0});
        measure('Open ' + count + ' steps', () => go('mouse', 'macros'), () => go('home'));
        const delay = $('[data-field="step-ms"]');
        delay.focus();
        measure('Edit delay in ' + count + ' steps', i => {
          delay.value = i % 2 ? '41' : '42';
          delay.dispatchEvent(new Event('input', {bubbles: true}));
        });
        if (m.steps[1].ms !== (samples % 2 ? 42 : 41)) throw Error('Delay edit lost');
        await flushSaves();
      }
      go('headset', 'sound');
      // The graph needs its ResizeObserver measurement before an edit can draw.
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const curve = () => $('.eq-curve').getAttribute('d');
      const startPath = curve();
      measure('Edit EQ gain', i => {
        const input = $('[data-field="band-gain"]');
        input.value = i % 2 ? '3' : '4';
        input.dispatchEvent(new Event('change', {bubbles: true}));
      });
      if (band().gain !== (samples % 2 ? 4 : 3)) throw Error('Gain edit lost');
      if (samples % 2 && curve() === startPath) throw Error('Gain edit did not draw');
      await flushSaves();
      go('home');
      for (const count of [10, 1000]) {
        mcfg().macros = Array.from({length: count}, (_, i) => ({
          id: 'test-' + i, name: 'Recording ' + i, mode: 'once', steps: [], repeat: 1
        }));
        measure('Quick switch, ' + count + ' macros', () => openSwitch(false), () => picker.close());
        const input = $('#quick-search');
        const search = query => {
          input.value = query;
          input.dispatchEvent(new Event('input', {bubbles: true}));
        };
        const verify = expected => {
          const list = $('#quick-results');
          const rows = $('#quick-rows');
          const first = list.querySelector('.quick-row');
          if (matches.length !== expected || !first || !list.textContent.includes('Recording 1')) {
            throw Error('Missing match for ' + input.value);
          }
          const height = first.getBoundingClientRect().height;
          if (!height || (rows ? rows.offsetHeight !== expected * height : list.childElementCount !== expected)) {
            throw Error('Unsettled results for ' + input.value);
          }
        };
        const all = () => search('recording');
        const narrow = () => search('recording 1');
        const filtered = mcfg().macros.filter(m => m.name.includes('1')).length;
        measure('Filter ' + count + ' macros', narrow, all, () => verify(filtered));
        measure('Show all ' + count + ' macros', all, narrow, () => verify(count));
        picker.close();
        mv.macroId = mcfg().macros[count - 1].id;
        measure('Open last of ' + count + ' macros', () => go('mouse', 'macros'), () => go('home'));
        if (currentMacro().id !== mv.macroId || !$('.mrow.sel')) throw Error('Missing selected macro');
        go('home');
      }
      return results;
    }""", samples)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ui", type=Path, default=UI)
    parser.add_argument("--baseline", type=Path, help="Path to an earlier app/ui tree")
    parser.add_argument("--samples", type=int, default=15)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("Choose at least one sample")
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel="msedge")
        def measure(ui):
            page = window(browser, ui=ui)
            try:
                return {k: median(v) for k, v in benchmark(page, args.samples).items()}
            finally:
                page.close()

        print(f"Edge {browser.version}, median of {args.samples} samples, input through layout in ms")
        before = measure(args.baseline) if args.baseline else {}
        results = measure(args.ui)
        assert not errors, errors
        for label, duration in results.items():
            if before:
                speed = f"{before[label] / duration:.1f}x" if duration else "< timer resolution"
                print(f"{label:<30} {before[label]:8.2f} -> {duration:8.2f}   {speed}", flush=True)
            else:
                print(f"{label:<30} {duration:8.2f}", flush=True)
        browser.close()
