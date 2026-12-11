"use strict";
// Headset pages: Sound (EQ presets, on the headset or in kit), Mic (noise suppression and mic settings), Device.

const GAIN_MAX = 10;
const Q_MIN = 0.2;
const Q_MAX = 10;
const F_MIN = 20;
const F_MAX = 20000;
const DB_RANGE = 12; // graph shows ±12 dB
const SAMPLE_RATE = 48000;
// Sonar's tone sliders, as measured on its output: one peak each, with the
// slider's value as the gain. Mirrors `TONE_FILTERS` in config.rs.
const TONE = [
  ["bass", "Bass", 80, 0.707],
  ["voice", "Voice", 2000, 0.5],
  ["treble", "Treble", 8000, 0.707],
];
const FILTERS = [
  ["peaking", "Peak", "PK"],
  ["lowShelf", "Low shelf", "LS"],
  ["highShelf", "High shelf", "HS"],
  ["lowPass", "Low pass", "LP"],
  ["highPass", "High pass", "HP"],
];
const AUTO_OFF = [[0, "Never"], [5, "5 min"], [10, "10 min"], [15, "15 min"], [30, "30 min"], [60, "1 hour"]];
const LED = ["Off", "Low", "Medium", "High"];
const MIC_SECONDS = 15; // MAX_SECONDS in mic_test.rs
const MIC_BARS = 180; // BARS in mic_test.rs
const MIC_FLOOR_DB = -60; // the bottom of the mic strip
const MIC_SILENT = 0.001; // a sample that never gets this loud has no sound in it

let H = null; // backend state: { config, headset, audio, configPath }
const hv = { band: 0, log: null, compare: "" };
const eqHistory = editHistory();
let installing = false;
// Why the last install or removal failed, shown on the Mic page until the next try.
let apoError = null;
let eqInstalling = false;
let eqError = null; // the same for kit's EQ, on the Sound page
// The rate the graph's filters are computed at: kit's EQ matches filters
// designed at 96 kHz, the way Sonar runs them.
const eqRate = 2 * SAMPLE_RATE;
let drag = null; // { i, rect } while a graph node is dragged
let toneSlider = null;
let graphSize = { w: 0, h: 0 };
// The Mic page's test, pushed by mic_test.rs: { mode, position, live, sample, error }.
let Mt = { mode: "idle", position: 0, live: [], sample: null, error: null };
let micWanted = "idle"; // what was last asked for; the mic test may not have started yet

const hcfg = () => H.config;
const preset = () => hcfg().presets.find((p) => p.id === hcfg().active) || hcfg().presets[0];
const band = () => preset().bands[hv.band];
const toneOf = (p) => p.tone || { bass: 0, voice: 0, treble: 0 };
const eqValues = (p) => ({ bands: p.bands, tone: toneOf(p) });
const comparison = () => hcfg().presets.find((p) => p.id === hv.compare && p.id !== hcfg().active);
const rememberEq = (group) => eqHistory.before(preset().id, eqValues(preset()), group);

function restoreEq(redo) {
  if (drag) return;
  const p = preset();
  const previous = eqHistory.take(p.id, eqValues(p), redo);
  if (!previous) return;
  cancelPreview();
  Object.assign(p, previous);
  headsetSaver.save(0);
  render();
}
const TONE_MAX = 12; // Sonar's slider range; TONE_MAX in config.rs
const num = (v, fallback) => (Number.isFinite(Number(v)) && String(v).trim() !== "" ? Number(v) : fallback);
const roundGain = (g) => Math.round(clamp(g, -GAIN_MAX, GAIN_MAX) * 2) / 2;
const roundQ = (q) => Math.round(clamp(q, Q_MIN, Q_MAX) * 1000) / 1000;
const roundFreq = (f) => Math.round(clamp(f, F_MIN, F_MAX));
const hasGain = (b) => b.filter === "peaking" || b.filter === "lowShelf" || b.filter === "highShelf";
const headsetSaver = makeSaver("headset_save", hcfg, (st) => {
  H.headset = st.headset;
  H.audio = st.audio;
});

// Live EQ in kit's EQ while dragging (saved when the drag ends).
let previewTimer = null;
// A preview still waiting would land after the drag's save and undo it.
function cancelPreview() {
  clearTimeout(previewTimer);
  previewTimer = null;
}
function preview() {
  if (previewTimer) return;
  previewTimer = setTimeout(() => {
    previewTimer = null;
    invoke("preview_eq", { bands: preset().bands, tone: toneOf(preset()) });
  }, 40);
}

function fmtFreq(f) {
  if (f >= 1000) return `${+(f / 1000).toFixed(f >= 10000 ? 1 : 2)}k`;
  return `${Math.round(f)}`;
}
const fmtTone = (g) => (g ? `${fmtGain(g)}<small> dB</small>` : "0");
const fmtGain = (g) => `${g > 0 ? "+" : g < 0 ? "−" : ""}${Math.abs(g).toFixed(1)}`;
const filterInfo = (f) => FILTERS.find((x) => x[0] === f) || FILTERS[0];

function headsetStatus() {
  const h = H.headset;
  if (h.connected) return { text: "On", live: true };
  if (h.present) return { text: "Off" };
  return { text: "Not found", hint: "Plug in the Nova 5 base station.", bad: true };
}

// Sonar's virtual devices hold the Windows default: apps then go through Sonar,
// not the headset, so our EQ and noise suppression aren't what they hear.
function sonarHolds() {
  const a = H.audio;
  return [a.defaultOutput, a.defaultInput].filter(Boolean).some((n) => /sonar/i.test(n));
}

function sonarNotice() {
  if (!sonarHolds()) return "";
  return `<div class="notice"><span class="grow">SteelSeries Sonar's virtual devices are the Windows default, so apps go through Sonar instead of the headset. Quit SteelSeries GG, then switch back.</span>
    <button class="btn quiet" data-act="use-headset">Use headset</button></div>`;
}

function defaultCell(key, span = 1) {
  const a = H.audio;
  if (sonarHolds()) return cell(key, "Windows default", "Sonar", { span, cls: "text warn" });
  if (!a.output) return cell(key, "Windows default", "Not connected", { span, cls: "text dim" });
  return cell(key, "Windows default", a.headsetIsDefault ? "This headset" : esc(a.defaultOutput || "None"), { span, cls: `text ${a.headsetIsDefault ? "" : "warn"}` });
}

function micCell(key) {
  const m = hcfg().mic;
  if (!H.audio.apoInstalled) return cell(key, "Mic", "Not set up", { cls: "text dim" });
  return cell(key, "Mic", m.denoise ? `Clean <small>${m.strength}%</small>` : "Unfiltered", { cls: `text ${m.denoise ? "" : "dim"}` });
}

function statusCellH(key) {
  const s = headsetStatus();
  return cell(key, "Status", statusMark(s), { cls: "text" });
}

// ---------- EQ math ----------
// RBJ audio-EQ-cookbook biquads, the same filter shapes the headset uses,
// at `eqRate`.

function coeffs(b) {
  const w = (2 * Math.PI * b.freq) / eqRate;
  const cos = Math.cos(w);
  const alpha = Math.sin(w) / (2 * b.q);
  const A = Math.pow(10, b.gain / 40);
  const sA = 2 * Math.sqrt(A) * alpha;
  switch (b.filter) {
    case "lowShelf":
      return [A * (A + 1 - (A - 1) * cos + sA), 2 * A * (A - 1 - (A + 1) * cos), A * (A + 1 - (A - 1) * cos - sA),
        A + 1 + (A - 1) * cos + sA, -2 * (A - 1 + (A + 1) * cos), A + 1 + (A - 1) * cos - sA];
    case "highShelf":
      return [A * (A + 1 + (A - 1) * cos + sA), -2 * A * (A - 1 + (A + 1) * cos), A * (A + 1 + (A - 1) * cos - sA),
        A + 1 - (A - 1) * cos + sA, 2 * (A - 1 - (A + 1) * cos), A + 1 - (A - 1) * cos - sA];
    case "lowPass":
      return [(1 - cos) / 2, 1 - cos, (1 - cos) / 2, 1 + alpha, -2 * cos, 1 - alpha];
    case "highPass":
      return [(1 + cos) / 2, -(1 + cos), (1 + cos) / 2, 1 + alpha, -2 * cos, 1 - alpha];
    default:
      return [1 + alpha * A, -2 * cos, 1 - alpha * A, 1 + alpha / A, -2 * cos, 1 - alpha / A];
  }
}

// Response of one band in dB at frequency f.
function bandDb(c, f) {
  const w = (2 * Math.PI * f) / eqRate;
  const c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
  const [b0, b1, b2, a0, a1, a2] = c;
  const nr = b0 + b1 * c1 + b2 * c2, ni = -(b1 * s1 + b2 * s2);
  const dr = a0 + a1 * c1 + a2 * c2, di = -(a1 * s1 + a2 * s2);
  return 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di));
}

// The tone sliders that aren't at 0, as bands.
function toneBands(p) {
  const t = toneOf(p);
  return TONE.filter(([k]) => t[k]).map(([k, , freq, q]) => ({ enabled: true, filter: "peaking", freq, gain: t[k], q }));
}

// The filters kit's EQ plays: the bands that are on, then the tone sliders.
// Mirrors `Preset::to_curve`.
function heardBands(p) {
  return [...p.bands.filter((b) => b.enabled), ...toneBands(p)];
}

// The biggest boost of what kit's EQ plays, in dB (0 if it only cuts): what
// kit's Auto preamp takes off. Mirrors `Preset::to_curve`.
function maxBoost(p) {
  const heard = heardBands(p).map(coeffs);
  let max = 0;
  for (let k = 0; k <= 400; k++) {
    const f = 20 * Math.pow(1000, k / 400);
    max = Math.max(max, heard.reduce((s, c) => s + bandDb(c, f), 0));
  }
  return max;
}

// ---------- sound page ----------

function presetStrip() {
  const tabs = hcfg().presets
    .map((p) => {
      const on = p.id === hcfg().active;
      return `<button class="stab ${on ? `sel ${H.audio.eqApoInstalled ? "live" : "stored"}` : ""}" data-act="preset" data-id="${esc(p.id)}" ${on ? `title="${H.audio.eqApoInstalled ? "Playing in kit's EQ" : "Plays once kit's EQ is installed"}"` : ""}><span class="pdot"></span>${esc(p.name)}</button>`;
    })
    .join("");
  return `<nav class="strip" aria-label="EQ presets">${tabs}<button class="tbtn" data-act="preset-new">${icons.plus}New preset</button></nav>`;
}

const GRAPH = { L: 38, R: 14, T: 12, B: 26 };

function graphSvg(p) {
  const { w: W, h: Ht } = graphSize;
  if (!W || !Ht) return "";
  const { L, R, T, B } = GRAPH;
  const lf0 = Math.log10(F_MIN), lf1 = Math.log10(F_MAX);
  const x = (f) => L + ((Math.log10(f) - lf0) / (lf1 - lf0)) * (W - L - R);
  const y = (db) => T + ((DB_RANGE - clamp(db, -DB_RANGE, DB_RANGE)) / (2 * DB_RANGE)) * (Ht - T - B);
  const active = p.bands.map((b, i) => ({ b, i })).filter((e) => e.b.enabled);
  const heard = heardBands(p).map(coeffs);
  const N = 220;
  const freqs = Array.from({ length: N + 1 }, (_, k) => Math.pow(10, lf0 + ((lf1 - lf0) * k) / N));
  const total = (f) => heard.reduce((s, c) => s + bandDb(c, f), 0);
  const pts = freqs.map((f) => [x(f), y(total(f))]);
  const line = pts.map(([px, py], k) => `${k ? "L" : "M"}${px.toFixed(1)},${py.toFixed(1)}`).join("");
  const zero = y(0);
  const fill = `${line}L${x(F_MAX).toFixed(1)},${zero}L${x(F_MIN).toFixed(1)},${zero}Z`;

  let grid = "";
  for (const f of [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000]) {
    grid += `<line class="eq-grid" x1="${x(f)}" y1="${T}" x2="${x(f)}" y2="${Ht - B}"/>`;
    grid += `<text class="eq-axis" x="${x(f)}" y="${Ht - 7}" text-anchor="middle">${fmtFreq(f)}</text>`;
  }
  for (let db = -DB_RANGE; db <= DB_RANGE; db += 6) {
    grid += `<line class="eq-grid ${db === 0 ? "zero" : ""}" x1="${L}" y1="${y(db)}" x2="${W - R}" y2="${y(db)}"/>`;
    grid += `<text class="eq-axis" x="${L - 8}" y="${y(db) + 4}" text-anchor="end">${db > 0 ? "+" : db < 0 ? "−" : ""}${Math.abs(db)}</text>`;
  }

  const sel = p.bands[hv.band];
  let selCurve = "";
  const reference = comparison();
  if (reference) {
    const filters = heardBands(reference).map(coeffs);
    const path = freqs.map((f, k) => {
      const db = filters.reduce((s, c) => s + bandDb(c, f), 0);
      return `${k ? "L" : "M"}${x(f).toFixed(1)},${y(db).toFixed(1)}`;
    }).join("");
    selCurve = `<path class="eq-reference" d="${path}"/>`;
  } else if (sel.enabled) {
    const c = coeffs(sel);
    selCurve = `<path class="eq-band-curve" d="${freqs.map((f, k) => `${k ? "L" : "M"}${x(f).toFixed(1)},${y(bandDb(c, f)).toFixed(1)}`).join("")}"/>`;
  }
  const nodes = active
    .map(({ b, i }) => {
      const nx = x(b.freq);
      const ny = hasGain(b) ? y(b.gain) : y(total(b.freq));
      return `<g class="eq-node ${i === hv.band ? "sel" : ""}" data-node="${i}">
        <circle class="hit" cx="${nx}" cy="${ny}" r="16"/><circle class="dot" cx="${nx}" cy="${ny}" r="9"/>
        <text x="${nx}" y="${ny}">${i + 1}</text></g>`;
    })
    .join("");

  return `<svg class="eq-svg ${drag ? "dragging" : ""}" viewBox="0 0 ${W} ${Ht}" data-graph="1" role="img" aria-label="EQ curve">
    ${grid}
    <path class="eq-fill" d="${fill}"/>
    ${selCurve}
    <path class="eq-curve" d="${line}"/>
    ${nodes}
    <g class="eq-probe" visibility="hidden"><line y1="${T}" y2="${Ht - B}"/><circle r="4"/></g>
  </svg>`;
}

function graphTools(p) {
  const options = hcfg().presets.filter((other) => other.id !== p.id).map((other) =>
    `<option value="${esc(other.id)}" ${other.id === hv.compare ? "selected" : ""}>${esc(other.name || "Untitled")}</option>`);
  return `<div class="graph-tools">
    ${eqHistory.buttons(p.id, "eq")}
    <span id="eq-position">${comparison() ? "Dashed line shows reference" : "Frequency response"}</span>
    <select aria-label="Compare EQ curves" data-field="compare" title="Overlay another curve without switching presets" ${options.length ? "" : "disabled"}>
      <option value="" ${comparison() ? "" : "selected"}>Compare with…</option>${options.join("")}
    </select>
  </div>`;
}

function probeCurve(e) {
  const svg = e.target.closest(".eq-svg");
  if (!svg || drag) return;
  const rect = svg.getBoundingClientRect();
  const { freq } = graphToValues(e.clientX, e.clientY, rect);
  const response = (p) => heardBands(p).reduce((s, b) => s + bandDb(coeffs(b), freq), 0);
  const db = response(preset());
  const { L, R, T, B } = GRAPH;
  const x = clamp(e.clientX - rect.left, L, rect.width - R);
  const y = T + (rect.height - T - B) * (1 - clamp(db / DB_RANGE, -1, 1)) / 2;
  const probe = svg.querySelector(".eq-probe");
  probe.setAttribute("transform", `translate(${x} 0)`);
  probe.setAttribute("visibility", "visible");
  probe.querySelector("circle").setAttribute("cy", y);
  const ref = comparison();
  $("#eq-position").textContent = `${freq} Hz   ${fmtGain(db)} dB${ref ? `   /   ${fmtGain(response(ref))} dB` : ""}`;
}

document.addEventListener("pointerout", (e) => {
  const svg = e.target.closest(".eq-svg");
  if (!svg || svg.contains(e.relatedTarget) || drag) return;
  svg.querySelector(".eq-probe").setAttribute("visibility", "hidden");
  $("#eq-position").textContent = comparison() ? "Dashed line shows reference" : "Frequency response";
});

function bandPlate(p) {
  const cells = p.bands.map((b, i) => {
    const cls = ["cell", "band", i === hv.band ? "sel" : "", b.enabled ? "" : "off"].join(" ");
    const detail = !b.enabled ? "Off" : hasGain(b) ? `${fmtGain(b.gain)}<small> dB</small>` : `Q ${b.q}`;
    return {
      span: 1,
      html: (end) => `<button class="${cls} ${end}" data-act="band" data-i="${i}" aria-pressed="${i === hv.band}" aria-label="Band ${i + 1}, ${b.freq} Hz, ${b.enabled ? filterInfo(b.filter)[1] : "off"}">
        <div class="cap">${i + 1} · <span class="btype">${filterInfo(b.filter)[2]}</span></div>
        <div class="val">${fmtFreq(b.freq)}</div><div class="bsub">${detail}</div></button>`,
    };
  });
  return plate(cells, 10, "bands");
}

function soundPage() {
  const p = preset();
  const b = band();
  const h = H.headset;
  const deleting = confirmDelete === p.id;
  const lastPreset = hcfg().presets.length < 2;
  const eq = eqHealth();
  const used = p.bands.filter((x) => x.enabled).length;
  const tone = toneOf(p);
  const toneRows = TONE.map(([k, label, freq]) => `<div class="tone-row" data-key="tone-${k}-${esc(p.id)}">
            <div class="sec-head"><span class="sec-title">${label}<small>${fmtFreq(freq)} Hz</small></span><span class="rval" id="v-tone-${k}">${fmtTone(tone[k])}</span></div>
            ${slider(`tone-${k}`, tone[k], TONE_MAX, false, label, -TONE_MAX, 0.1)}
          </div>`).join("");
  const filterOpts = FILTERS.map(([id, label]) => `<button class="choice ${b.filter === id ? "on" : ""}" data-act="filter" data-filter="${id}" role="radio" aria-checked="${b.filter === id}">${label}</button>`).join("");
  return `<div class="page devpage" data-key="headset-sound">
    ${presetStrip()}
    <div class="work">
      <section class="canvas">
        ${sonarNotice()}
        <div class="canvas-head">
          <input class="pname" data-key="${esc(p.id)}" data-field="preset-name" value="${esc(p.name)}" spellcheck="false" maxlength="40" aria-label="Preset name" />
          <div class="pactions">
            ${!H.audio.eqApoInstalled ? `<span class="off-mark" title="Install kit's EQ below">Not playing</span>` :
              `<span class="${MARK[eq.level]}" title="${esc(eq.text)}">${eq.level === "bad" ? "Check EQ" : eq.level === "live" ? "In kit" : "Standby"}</span>`}
            <button class="tbtn" data-act="preset-duplicate">${icons.copy}Duplicate</button>
            <button class="tbtn ${deleting ? "confirm" : "danger"}" data-act="preset-delete" ${lastPreset ? "disabled" : ""}>${icons.trash}${deleting ? "Confirm delete" : "Delete"}</button>
          </div>
        </div>
        ${plate([statusCellH("status"), battery("bat", h.connected ? h.battery : null, h.charging), cell("bands", "Bands in use", `${used}<small>of 10</small>`), defaultCell("default")])}
        ${graphTools(p)}
        <div class="eq-wrap" id="eq-wrap">${graphSvg(p)}</div>
        ${bandPlate(p)}
      </section>
      <aside class="panel">
        <section class="sec">
          <div class="sec-head">
            <span class="sec-title">Band ${hv.band + 1}<small>${b.enabled ? filterInfo(b.filter)[1] : "off"}</small></span>
            <label class="switch" title="Band on or off"><input type="checkbox" data-field="band-enabled" ${b.enabled ? "checked" : ""} aria-label="Band ${hv.band + 1} on" /><span></span></label>
          </div>
          <div class="choices" role="radiogroup" aria-label="Filter type">${filterOpts}</div>
        </section>
        <section class="sec">
          <div class="fieldrow" data-key="band-${esc(p.id)}-${hv.band}">
            <label><span class="cap">Frequency (Hz)</span><input class="field" type="number" data-field="band-freq" value="${b.freq}" min="${F_MIN}" max="${F_MAX}" /></label>
            <label><span class="cap">Gain (dB)</span><input class="field" type="number" step="0.5" data-field="band-gain" value="${b.gain}" ${hasGain(b) ? "" : "disabled"} /></label>
            <label><span class="cap">Width (Q)</span><input class="field" type="number" step="0.1" data-field="band-q" value="${b.q}" /></label>
          </div>
          <p class="hint">Drag a point to move it. Scroll to adjust its width. Double-click the graph to add a band.</p>
          <button class="tbtn flatten" data-act="band-reset">${icons.reset}Flatten band ${hv.band + 1}</button>
        </section>
        <section class="sec">
          ${toneRows}
        </section>
        ${eqEngineSection(p)}
        <section class="sec">
          <p class="hint">kit's EQ runs inside Windows on the headset's output, after every app is mixed, so it applies to everything you hear, even when kit isn't running. The headset's own EQ is kept flat.</p>
        </section>
      </aside>
    </div>
  </div>`;
}

// kit's EQ on the headset's output: installed or not, and its preamp.
function eqEngineSection(p) {
  const h = hcfg().headset;
  const a = H.audio;
  let status;
  if (eqInstalling) {
    status = `<div class="state-line"><span class="off-mark">Installing… approve the Windows prompt.</span></div>`;
  } else if (!a.output) {
    status = `<div class="state-line warn">The Arctis Nova 5 isn't connected.</div>`;
  } else if (a.eqApoInstalled && a.eqApoOutdated) {
    status = `<div class="state-line warn"><span class="grow">This version of kit has a newer EQ. Windows asks for permission once to update it.</span>
      <button class="btn" data-act="eq-update">${icons.shield}Update</button></div>`;
  } else if (a.eqApoInstalled) {
    status = `<div class="state-line"><span class="live-mark">Active on ${esc(a.output)}</span>
      <span class="grow"></span><button class="tbtn danger" data-act="eq-uninstall">Remove</button></div>`;
  } else {
    status = `<div class="state-line warn"><span class="grow">Not installed, so no EQ plays. Windows asks for permission once.</span>
      <button class="btn" data-act="eq-install">${icons.shield}Install</button></div>`;
  }
  if (eqError && !eqInstalling) status += `<div class="state-line bad">${esc(eqError)}</div>`;
  if (a.eqApoInstalled && !eqInstalling) status += eqHealthLine();
  const boost = maxBoost(p);
  const preamp = a.eqApoInstalled
    ? `<div class="row"><div class="rtitle">Preamp</div>
        <div class="seg"><button class="${h.preamp === "auto" ? "on" : ""}" data-act="preamp" data-v="auto">Auto ${boost > 0.05 ? `−${boost.toFixed(1)} dB` : "0 dB"}</button><button class="${h.preamp === "off" ? "on" : ""}" data-act="preamp" data-v="off">Off, like Sonar</button></div></div>
      <p class="hint">${h.preamp === "auto"
        ? "Turned down by the curve's biggest boost, so nothing is ever limited: the cleanest sound. Turn the volume up to make up for it."
        : "As loud as Sonar. Boosts push loud music past full scale, and a limiter holds it just under, as Windows' own limiter did for Sonar: loud, bass-heavy music plays a few dB lower and denser."}</p>`
    : "";
  return `<section class="sec">
    <div class="sec-head"><span class="sec-title">kit's EQ<small>as Sonar ran it</small></span></div>
    <p class="hint">Runs in Windows on the headset's output in floating point, with Sonar's exact filter shapes (as computed at 96 kHz). Quit Sonar first, or its EQ adds to this one.</p>
    ${status}
    ${preamp}
  </section>`;
}

// The graph is drawn in real pixels, so re-render when its box changes size.
let resizeObserver = null;
function watchGraph() {
  const wrap = $("#eq-wrap");
  if (!wrap) {
    resizeObserver?.disconnect();
    return;
  }
  const r = wrap.getBoundingClientRect();
  if (Math.round(r.width) !== graphSize.w || Math.round(r.height) !== graphSize.h) {
    graphSize = { w: Math.round(r.width), h: Math.round(r.height) };
    requestAnimationFrame(render);
  }
  if (!resizeObserver) {
    resizeObserver = new ResizeObserver(() => {
      const el = $("#eq-wrap");
      if (!el) return;
      const rr = el.getBoundingClientRect();
      if (Math.round(rr.width) !== graphSize.w || Math.round(rr.height) !== graphSize.h) render();
    });
  }
  resizeObserver.disconnect();
  resizeObserver.observe(wrap);
}

// Pixel position in the graph -> frequency / gain.
function graphToValues(clientX, clientY, rect) {
  const { L, R, T, B } = GRAPH;
  const lf0 = Math.log10(F_MIN), lf1 = Math.log10(F_MAX);
  const fx = clamp((clientX - rect.left - L) / (rect.width - L - R), 0, 1);
  const fy = clamp((clientY - rect.top - T) / (rect.height - T - B), 0, 1);
  return { freq: roundFreq(Math.pow(10, lf0 + fx * (lf1 - lf0))), gain: roundGain(DB_RANGE - fy * 2 * DB_RANGE) };
}

// ---------- mic page ----------

const onMicPage = () => view.page === "headset" && view.headset === "mic";
const fmtSecs = (s) => `0:${String(Math.round(s)).padStart(2, "0")}`;

// In dB, so the noise floor shows up next to speech. Bars grow from the middle
// of a 100-unit-tall strip with one unit per bar across.
function micBars(bars, start) {
  return bars
    .map((peak, i) => {
      const db = 20 * Math.log10(Math.max(peak, 1e-6));
      const h = Math.max(1, (clamp(db - MIC_FLOOR_DB, 0, -MIC_FLOOR_DB) / -MIC_FLOOR_DB) * 46);
      return `M${start + i + 0.5} ${(50 - h).toFixed(1)}V${(50 + h).toFixed(1)}`;
    })
    .join("");
}

function micWave() {
  const live = Mt.mode === "recording" || Mt.mode === "listening";
  const bars = live ? Mt.live : Mt.sample?.bars || [];
  const played = Mt.mode === "playing" ? Math.round((Mt.position / MIC_SECONDS) * MIC_BARS) : 0;
  return `<svg viewBox="0 0 ${MIC_BARS} 100" preserveAspectRatio="none" aria-hidden="true">
    <path class="mw-rule" d="M0 50H${MIC_BARS}"/>
    <path class="mw-bars ${live ? "live" : ""} ${Mt.mode === "playing" ? "ahead" : ""}" d="${micBars(bars.slice(played), played)}"/>
    <path class="mw-played" d="${micBars(bars.slice(0, played), 0)}"/>
  </svg>`;
}

function micLine() {
  const s = Mt.sample;
  const made = s && (s.strength == null ? "without noise suppression" : `with noise suppression at ${s.strength}%`);
  if (Mt.mode === "recording") return `<div class="state-line mic-rec"><span class="rec-dot"></span><span class="rec-time"><span id="mic-pos">${fmtSecs(Mt.position)}</span> of ${fmtSecs(MIC_SECONDS)}</span></div>`;
  if (Mt.mode === "listening") return `<div class="state-line"><span class="live-mark">Listening to ${esc(H.audio.input || "the mic")}</span></div>`;
  if (Mt.mode === "playing") return `<div class="state-line"><span><span id="mic-pos">${fmtSecs(Mt.position)}</span> of ${fmtSecs(s.seconds)}, recorded ${made}</span></div>`;
  if (!s) return `<div class="state-line">Nothing recorded yet.</div>`;
  if (s.bars.length && Math.max(...s.bars) < MIC_SILENT) return `<div class="state-line warn">There's no sound in this sample. Check that the headset is on and the mic isn't muted.</div>`;
  return `<div class="state-line">${fmtSecs(s.seconds)} recorded ${made}</div>`;
}

function micTestRows() {
  const a = H.audio;
  const s = Mt.sample;
  const recording = Mt.mode === "recording";
  const playing = Mt.mode === "playing";
  const ready = s && !recording; // Play takes over as the main button once there's a sample
  return `<h2 class="h2">Mic test</h2>
    <div class="row col">
      <div class="row-head">
        <div><div class="rtitle">Record a sample</div>
        <p class="hint">Records up to ${MIC_SECONDS} seconds and plays them back in the headphones, so you hear what apps get from the mic, noise suppression included. The sample is gone when you close the window.</p></div>
        <div class="mic-btns">
          <button class="btn ${ready ? "quiet" : ""}" data-act="mic-record" ${a.input ? "" : "disabled"}>${recording ? `${icons.stop}Stop` : `<span class="rdot"></span>Record`}</button>
          <button class="btn ${ready ? "" : "quiet"}" data-act="mic-play" ${ready && a.output ? "" : "disabled"}>${playing ? `${icons.stop}Stop` : `${icons.play}Play`}</button>
        </div>
      </div>
      <div class="mic-wave" id="mic-wave">${micWave()}</div>
      ${micLine()}
      ${Mt.error ? `<div class="state-line bad">${esc(Mt.error)}</div>` : ""}
    </div>
    <div class="row">
      <div><div class="rtitle">Listen live</div><p class="hint">Plays the mic in the headphones as you talk, after noise suppression and a little late, so you can hear the settings above change. Turn sidetone off first, or you'll hear the raw mic on top.</p></div>
      <label class="switch"><input type="checkbox" data-field="mic-listen" ${Mt.mode === "listening" ? "checked" : ""} ${a.input && a.output ? "" : "disabled"} aria-label="Listen live" /><span></span></label>
    </div>`;
}

// What kit's APOs report from inside Windows' audio engine (null until one has
// loaded since the audio service started).
function micHealth() {
  const m = H.audio.apoHealth?.mic;
  if (!m) return { level: "off", text: "Not loaded by Windows' audio engine yet: it loads when an app opens the mic." };
  if (m.failed) return { level: "bad", text: "Stopped after an error and passes the mic through. Repair audio effects in Settings, or restart the PC." };
  if (m.model === "failed") return { level: "bad", text: "The noise model couldn't load, so the mic passes through. Repair audio effects in Settings." };
  if (m.otherRate && !m.denoising) return { level: "warn", text: `The mic runs at ${m.otherRate / 1000} kHz; noise suppression needs 48 kHz (Sound settings, the mic's Advanced tab), so it passes through.` };
  if (!m.streams) return { level: "off", text: "Loaded, waiting for an app to open the mic." };
  if (m.model === "loading") return { level: "off", text: "Loading the noise model…" };
  const dropouts = m.underruns ? ` · fell behind ${m.underruns} time${m.underruns === 1 ? "" : "s"} since Windows audio started` : "";
  return { level: "live", text: `Running in Windows' audio engine${m.modelMs ? ` · model loaded in ${(m.modelMs / 1000).toFixed(1)} s` : ""}${dropouts}` };
}

function eqHealth() {
  const e = H.audio.apoHealth?.eq;
  if (!e) return { level: "off", text: "Not loaded by Windows' audio engine yet: it loads when something plays." };
  if (e.failed) return { level: "bad", text: "Stopped after an error and passes audio through. Repair audio effects in Settings, or restart the PC." };
  if (e.curveError) return { level: "bad", text: "The EQ curve kit sent couldn't be read, so audio passes through. Change any band to send it again." };
  if (!e.streams) return { level: "off", text: "Loaded, waiting for sound." };
  return { level: e.on ? "live" : "off", text: e.on ? `Running in Windows' audio engine at ${e.rate / 1000} kHz` : "Loaded, passing audio through (switched off)" };
}

const MARK = { live: "live-mark", off: "off-mark", warn: "off-mark warn", bad: "off-mark bad" };
const healthLine = ({ level, text }) => `<div class="state-line"><span class="${MARK[level]}">${esc(text)}</span></div>`;
const micHealthLine = () => healthLine(micHealth());
const eqHealthLine = () => healthLine(eqHealth());

function micPage() {
  const m = hcfg().mic;
  const h = hcfg().headset;
  const a = H.audio;
  let status;
  if (installing) {
    status = `<div class="state-line"><span class="off-mark">Installing… approve the Windows prompt.</span></div>`;
  } else if (!a.input) {
    status = `<div class="state-line warn">The Arctis Nova 5 microphone isn't connected.</div>`;
  } else if (a.apoInstalled && a.apoOutdated) {
    status = `<div class="state-line warn"><span class="grow">This version of kit has better noise suppression. Windows asks for permission once to update it.</span>
      <button class="btn" data-act="apo-install">${icons.shield}Update</button></div>`;
  } else if (a.apoInstalled) {
    status = `<div class="state-line">${m.denoise ? `<span class="live-mark">Active on ${esc(a.input)}</span>` : `<span class="off-mark">Installed on ${esc(a.input)}, switched off</span>`}
      <span class="grow"></span><button class="tbtn danger" data-act="apo-uninstall">Remove</button></div>`;
  } else {
    status = `<div class="state-line warn"><span class="grow">Not installed yet. Windows asks for permission once.</span>
      <button class="btn" data-act="apo-install">${icons.shield}Install</button></div>`;
  }
  if (apoError && !installing) status += `<div class="state-line bad">${esc(apoError)}</div>`;
  if (a.apoInstalled && !installing) status += micHealthLine();
  return `<div class="page fpage" data-key="headset-mic"><div class="fpage-inner">
    ${sonarNotice()}
    <h1 class="h1">Microphone</h1>

    <div class="row col">
      <div class="row-head">
        <div><div class="rtitle">Noise suppression</div>
        <p class="hint">Removes keyboard, fan and room noise from the headset mic before any app hears it. It runs inside Windows' audio engine on the real "Headset Microphone", so Discord, games and everything else get the clean mic with no virtual device to pick.</p></div>
        <label class="switch" ${a.apoInstalled ? "" : 'title="Install noise suppression first"'}><input type="checkbox" data-field="denoise" ${m.denoise && a.apoInstalled ? "checked" : ""} ${a.apoInstalled ? "" : "disabled"} aria-label="Noise suppression" /><span></span></label>
      </div>
      ${status}
    </div>
    <div class="row col">
      <div class="row-head"><div class="rtitle">Strength</div><span class="rval" id="v-strength">${m.strength}%</span></div>
      ${slider("strength", m.strength, 100, !m.denoise || !a.apoInstalled, "Noise suppression strength")}
      <div class="scale"><span>Light</span><span>Full</span></div>
      <p class="hint">Below 100% some of the original sound is mixed back in, which keeps your voice more natural. Sonar's setting was 90%.</p>
    </div>

    ${micTestRows()}

    <h2 class="h2">On the headset</h2>
    <div class="row col">
      <div class="row-head"><div class="rtitle">Mic volume</div><span class="rval" id="v-micVolume">${h.micVolume}</span></div>
      ${slider("micVolume", h.micVolume, 15, false, "Mic volume")}
      <p class="hint">Hardware gain on the headset, applied before noise suppression.</p>
    </div>
    <div class="row col">
      <div class="row-head"><div class="rtitle">Sidetone</div><span class="rval" id="v-sidetone">${h.sidetone || "Off"}</span></div>
      ${slider("sidetone", h.sidetone, 10, false, "Sidetone")}
      <p class="hint">How much of your own voice you hear in the headphones. It's the raw mic, looped back inside the headset before noise suppression, so breathing, air on the mic and fan noise come through as a hiss or wind sound. Turn it off if you hear that; nobody else hears it.</p>
    </div>
    <div class="row">
      <div><div class="rtitle">Mute light</div><p class="hint">Brightness of the red light on the mic while muted.</p></div>
      <div class="seg">${LED.map((l, i) => `<button class="${h.micLed === i ? "on" : ""}" data-act="led" data-v="${i}">${l}</button>`).join("")}</div>
    </div>
  </div></div>`;
}

// ---------- device page ----------

function headsetDevicePage() {
  const c = hcfg();
  const h = H.headset;
  const a = H.audio;
  const line = (label, name, def) => {
    if (!name) return `<div class="dev-line"><span class="cap">${label}</span><span class="muted">Not connected</span></div>`;
    return `<div class="dev-line"><span class="cap">${label}</span><span>${esc(name)}</span>${def === name ? '<span class="ok">default</span>' : `<span class="muted">Windows default: ${esc(def || "none")}</span>`}</div>`;
  };
  const s = headsetStatus();
  return `<div class="page fpage" data-key="headset-device"><div class="fpage-inner">
    ${sonarNotice()}
    <h1 class="h1">${PRODUCTS.headset.name}</h1>
    ${plate([
      statusCellH("status"),
      battery("bat", h.connected ? h.battery : null, h.charging),
      cell("base", "Base station", h.present ? "Connected" : "Not found", { cls: `text ${h.present ? "" : "bad"}` }),
      defaultCell("default"),
    ])}
    ${s.hint ? `<p class="hint">${s.hint}</p>` : ""}

    <h2 class="h2">Windows audio</h2>
    <div class="row col">
      <div class="row-head">
        <div><div class="rtitle">Keep the headset as the default device</div>
        <p class="hint">Whenever the Nova 5 connects, make it the Windows default output and mic, including for calls. Picking another device yourself still works.</p></div>
        <label class="switch"><input type="checkbox" data-field="keepDefault" ${c.keepDefault ? "checked" : ""} aria-label="Keep the headset as the default device" /><span></span></label>
      </div>
      ${line("Output", a.output, a.defaultOutput)}
      ${line("Mic", a.input, a.defaultInput)}
      ${a.output && !a.headsetIsDefault ? `<div><button class="btn quiet" data-act="use-headset">Use headset now</button></div>` : ""}
      ${a.error ? `<div class="state-line bad">${esc(a.error)}</div>` : ""}
    </div>

    <h2 class="h2">Power and hearing</h2>
    <div class="row">
      <div><div class="rtitle">Turn off when idle</div><p class="hint">The headset switches itself off after this long without sound.</p></div>
      <div class="seg">${AUTO_OFF.map(([v, l]) => `<button class="${c.headset.autoOff === v ? "on" : ""}" data-act="auto-off" data-v="${v}">${l}</button>`).join("")}</div>
    </div>
    <div class="row">
      <div><div class="rtitle">Volume limiter</div><p class="hint">Caps the headset's maximum loudness for hearing safety, as SteelSeries ships it. SteelSeries doesn't say by how much. Turn it off if the headset isn't loud enough at full volume.</p></div>
      <label class="switch"><input type="checkbox" data-field="volumeLimiter" ${c.headset.volumeLimiter ? "checked" : ""} aria-label="Volume limiter" /><span></span></label>
    </div>
    <p class="hint">Keep SteelSeries GG closed or uninstalled: it changes the same headset settings.</p>
  </div></div>`;
}

// ---------- actions ----------

async function activatePreset(id) {
  // Send pending edits first, or the state that comes back would drop them.
  if (!(await headsetSaver.flush())) return;
  cancelPreview();
  onHeadsetState(await invoke("activate_preset", { id }));
  render();
}

async function setApo(install) {
  if (!(await headsetSaver.flush())) return;
  leaveMic(); // the audio service restarts
  installing = true;
  apoError = null;
  render();
  try {
    H = await invoke("set_apo_installed", { install });
    toast(install ? "Noise suppression installed" : "Noise suppression removed");
  } catch (err) {
    apoError = String(err);
  } finally {
    installing = false;
    render();
  }
}

// Install, update or remove kit's EQ on the headset output.
async function setEqApo(install) {
  if (!(await headsetSaver.flush())) return;
  eqInstalling = true;
  eqError = null;
  render();
  try {
    H = await invoke("set_eq_apo_installed", { install });
    toast(install ? "kit's EQ installed" : "kit's EQ removed; no EQ plays until it's installed again");
  } catch (err) {
    eqError = String(err);
    H = await invoke("headset_state");
  } finally {
    eqInstalling = false;
    render();
  }
}

// Pending edits go first, so a sample is labelled with the strength it was recorded at.
async function setMicTest(mode) {
  micWanted = mode;
  if (!(await headsetSaver.flush()) && mode !== "idle") return;
  if (micWanted === mode) invoke("set_mic_test", { mode });
}

// Nothing here is worth keeping going out of sight, least of all the mic in your ears.
function leaveMic() {
  const running = Mt.mode !== "idle" || micWanted !== "idle";
  micWanted = "idle";
  if (running) invoke("set_mic_test", { mode: "idle" });
}

// Updates come 20 times a second while the test runs: only a new mode redraws the page.
function onMicTest(payload) {
  const changed = payload.mode !== Mt.mode;
  Mt = payload;
  if (changed) {
    render();
    // A clicked switch keeps focus, and the patcher leaves focused inputs alone.
    const listen = $('[data-field="mic-listen"]');
    if (listen) listen.checked = Mt.mode === "listening";
    return;
  }
  const wave = $("#mic-wave");
  if (wave) wave.innerHTML = micWave();
  const pos = $("#mic-pos");
  if (pos) pos.textContent = fmtSecs(Mt.position);
}

// A band edit: update the headset live, save shortly after.
function bandChanged(delay = 250) {
  if (delay) preview();
  else cancelPreview();
  headsetSaver.save(delay);
  render();
}

Object.assign(handlers, {
  "eq-undo": () => restoreEq(false),
  "eq-redo": () => restoreEq(true),
  preset(el) {
    if (el.dataset.id !== hcfg().active) activatePreset(el.dataset.id);
  },
  async "preset-new"() {
    const p = {
      id: newId(),
      name: `Preset ${hcfg().presets.length + 1}`,
      bands: [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000].map((freq) => ({ enabled: true, filter: "peaking", freq, gain: 0, q: 1.414 })),
      tone: { bass: 0, voice: 0, treble: 0 },
    };
    hcfg().presets.push(p);
    headsetSaver.save(0);
    await activatePreset(p.id);
    focusTitle();
  },
  async "preset-duplicate"() {
    const p = structuredClone(preset());
    p.id = newId();
    p.name = `${p.name} copy`;
    hcfg().presets.push(p);
    headsetSaver.save(0);
    await activatePreset(p.id);
    focusTitle();
  },
  "preset-delete"() {
    const p = preset();
    armDelete(p.id, async () => {
      const i = hcfg().presets.indexOf(p);
      eqHistory.clear(p.id);
      hcfg().presets.splice(i, 1);
      const next = hcfg().presets[Math.max(0, i - 1)];
      headsetSaver.save(0);
      await activatePreset(next.id);
      toast(`Deleted "${p.name}"`);
    });
  },
  band(el) {
    hv.band = Number(el.dataset.i);
    render();
  },
  filter(el) {
    const b = band();
    if (b.filter === el.dataset.filter && b.enabled) return;
    rememberEq();
    b.filter = el.dataset.filter;
    b.enabled = true;
    bandChanged(0);
  },
  "band-reset"() {
    if (band().filter === "peaking" && !band().gain && band().q === 1.414) return;
    rememberEq();
    Object.assign(band(), { filter: "peaking", gain: 0, q: 1.414 });
    bandChanged(0);
  },
  led(el) {
    hcfg().headset.micLed = Number(el.dataset.v);
    headsetSaver.save(0);
    render();
  },
  "auto-off"(el) {
    hcfg().headset.autoOff = Number(el.dataset.v);
    headsetSaver.save(0);
    render();
  },
  "use-headset"() {
    invoke("use_headset");
    toast("Switching Windows to the headset…");
  },
  "apo-install"() {
    setApo(true);
  },
  "eq-update"() {
    setEqApo(true);
  },
  "eq-install"() {
    setEqApo(true);
  },
  "eq-uninstall"() {
    setEqApo(false);
  },
  preamp(el) {
    hcfg().headset.preamp = el.dataset.v;
    headsetSaver.save(0);
    render();
  },
  "apo-uninstall"() {
    setApo(false);
  },
  "mic-record"() {
    setMicTest(Mt.mode === "recording" ? "idle" : "recording");
  },
  "mic-play"() {
    setMicTest(Mt.mode === "playing" ? "idle" : "playing");
  },
});

Object.assign(inputFields, {
  "preset-name"(el) {
    preset().name = el.value;
    headsetSaver.save();
    render();
  },
});
for (const f of ["strength", "micVolume", "sidetone"]) {
  inputFields[f] = (el) => {
    const v = Number(el.value);
    el.style.setProperty("--p", `${(v / Number(el.max)) * 100}%`);
    (f === "strength" ? hcfg().mic : hcfg().headset)[f] = v;
    const label = $(`#v-${f}`);
    if (label) label.textContent = f === "strength" ? `${v}%` : f === "sidetone" && !v ? "Off" : `${v}`;
    headsetSaver.save(300);
  };
}

// The tone sliders redraw only the graph while dragged, so the slider keeps the
// pointer; letting go saves the preset.
for (const [k] of TONE) {
  inputFields[`tone-${k}`] = (el) => {
    const v = Number(el.value);
    el.style.setProperty("--p", `${((v + TONE_MAX) / (2 * TONE_MAX)) * 100}%`);
    const p = preset();
    if (toneSlider !== el) {
      rememberEq();
      toneSlider = el;
    }
    p.tone = { ...toneOf(p), [k]: v };
    $(`#v-tone-${k}`).innerHTML = fmtTone(v);
    $("#eq-wrap").innerHTML = graphSvg(p);
    preview();
  };
  changeFields[`tone-${k}`] = (el) => {
    toneSlider = null;
    const p = preset();
    p.tone = { ...toneOf(p), [k]: Number(el.value) };
    cancelPreview();
    headsetSaver.save(0);
    render();
  };
}

Object.assign(changeFields, {
  compare(el) {
    hv.compare = el.value;
    render();
  },
  "band-enabled"(el) {
    rememberEq();
    band().enabled = el.checked;
    bandChanged(0);
  },
  "band-freq"(el) {
    if (band().freq !== roundFreq(num(el.value, band().freq))) rememberEq();
    band().freq = roundFreq(num(el.value, band().freq));
    bandChanged(0);
  },
  "band-gain"(el) {
    if (band().gain !== roundGain(num(el.value, band().gain))) rememberEq();
    band().gain = roundGain(num(el.value, band().gain));
    bandChanged(0);
  },
  "band-q"(el) {
    if (band().q !== roundQ(num(el.value, band().q))) rememberEq();
    band().q = roundQ(num(el.value, band().q));
    bandChanged(0);
  },
  denoise(el) {
    hcfg().mic.denoise = el.checked;
    headsetSaver.save(0);
    render();
  },
  "mic-listen"(el) {
    setMicTest(el.checked ? "listening" : "idle");
  },
  keepDefault(el) {
    hcfg().keepDefault = el.checked;
    headsetSaver.save(0);
    render();
  },
  volumeLimiter(el) {
    hcfg().headset.volumeLimiter = el.checked;
    headsetSaver.save(0);
    render();
  },
});

// ---------- graph dragging ----------

document.addEventListener("pointerdown", (e) => {
  const node = e.target.closest("[data-node]");
  if (!node || e.button !== 0) return;
  e.preventDefault();
  hv.band = Number(node.dataset.node);
  drag = { i: hv.band, rect: $(".eq-svg").getBoundingClientRect(), pointer: e.pointerId, changed: false };
  // Keep the pointer while dragging, so the release is seen even outside the window.
  try {
    document.documentElement.setPointerCapture(e.pointerId);
  } catch {}
  render();
});

function endDrag() {
  if (!drag) return;
  try {
    document.documentElement.releasePointerCapture(drag.pointer);
  } catch {}
  const changed = drag.changed;
  drag = null;
  if (changed) {
    cancelPreview();
    headsetSaver.save(0);
  }
  render();
}

document.addEventListener("pointermove", (e) => {
  if (!drag) return probeCurve(e);
  // The button came up without a pointerup reaching us (focus lost mid-drag).
  if (!(e.buttons & 1)) return endDrag();
  const b = preset().bands[drag.i];
  const v = graphToValues(e.clientX, e.clientY, drag.rect);
  if (b.freq === v.freq && (!hasGain(b) || b.gain === v.gain)) return;
  if (!drag.changed) rememberEq();
  drag.changed = true;
  b.freq = v.freq;
  if (hasGain(b)) b.gain = v.gain;
  preview();
  render();
});

document.addEventListener("pointerup", endDrag);
document.addEventListener("pointercancel", endDrag);
document.addEventListener("lostpointercapture", endDrag);
window.addEventListener("blur", endDrag);

document.addEventListener(
  "wheel",
  (e) => {
    if (!e.target.closest(".eq-svg")) return;
    e.preventDefault();
    const b = band();
    if (!b.enabled || drag) return;
    const next = roundQ(b.q * (e.deltaY < 0 ? 1.12 : 1 / 1.12));
    if (next === b.q) return;
    rememberEq(`width-${hv.band}`);
    b.q = next;
    bandChanged(400);
  },
  { passive: false },
);

document.addEventListener("dblclick", (e) => {
  const svg = e.target.closest(".eq-svg");
  if (!svg || e.target.closest("[data-node]")) return;
  const i = preset().bands.findIndex((b) => !b.enabled);
  if (i < 0) {
    toast("All 10 bands are in use. Turn one off first.");
    return;
  }
  const v = graphToValues(e.clientX, e.clientY, svg.getBoundingClientRect());
  rememberEq();
  Object.assign(preset().bands[i], { enabled: true, filter: "peaking", freq: v.freq, gain: v.gain, q: 1 });
  hv.band = i;
  bandChanged(0);
});

function onHeadsetState(payload) {
  if (payload.config.active !== hcfg().active) {
    cancelPreview();
    if (drag) endDrag();
    if (toneSlider) {
      toneSlider = null;
      headsetSaver.save(0);
    }
    if (payload.config.active === hv.compare) hv.compare = hcfg().active;
  }
  if (headsetSaver.unsaved() || drag || toneSlider) {
    // Keep edits the backend doesn't have yet; take only what the tray changes
    // (preset, noise suppression), or the pending save would undo it.
    const config = { ...hcfg(), active: payload.config.active, mic: { ...hcfg().mic, denoise: payload.config.mic.denoise } };
    H = { ...payload, config };
  } else {
    H = payload;
  }
}
