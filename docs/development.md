# Development

## Building and testing

Requires Rust (MSVC toolchain) and the Tauri CLI (`cargo install tauri-cli`).

```
cargo build --release -p kit-apo            # first: the app's build checks this DLL exists (it bundles it)
cargo build -p kit && target\debug\kit.exe  # run the app (debug)
cd app/src-tauri && cargo tauri build       # release exe + installer (needs the updater signing key)
cargo test                                  # unit tests (VIA codes and macros, EQ and lighting config, denoise)
cargo clippy --workspace --all-targets      # lints; kept free of warnings
python scripts/audit.py                     # dependency advisories (requires cargo-audit)
cargo run -p mouse-probe                    # mouse hardware test: device info
cargo run -p mouse-probe -- dpi 800         # set DPI directly
cargo run -p mouse-probe -- keyboard        # Logitech keyboard: features, lighting zones and effects
cargo run -p headset-probe                  # headset hardware test: status, EQ, settings
cargo run -p headset-probe -- devices       # audio endpoints and defaults
cargo run -p headset-probe -- kit-dll target/release/kit_apo.dll       # check the release EQ offline
cargo run -p headset-probe -- capture out game direct   # measure Sonar's Game path (see docs/sonar-eq.md)
cargo run -p headset-probe -- kit-dll target/release/kit_apo.dll out   # kit's EQ DLL, offline, against that
```

The [audit script](../scripts/audit.py) checks the whole lockfile. It skips the Linux single-instance
plugin's [D-Bus advisory](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) only when Cargo
confirms `zbus` is absent from the Windows build with all features enabled. Run `cargo audit` directly
to include that advisory. The separate model parser exception is documented in `.cargo/audit.toml`.

The short `kit-dll` check runs synthetic stereo samples through the release DLL's COM interface
and compares every sample with the reference processor. Both `kit-dll` modes use a private,
temporary registry key. They work without a headset or an installed APO and leave the live EQ
settings alone.

`scripts/ui-preview.sh` serves the UI in a normal browser against a fake backend (`scripts/ui-mock.js`), for UI work
on a machine without the devices. With Edge and Python installed, the following commands run the same
window checks as CI. They load the bundled files at the minimum window size, use mock devices and
fulfill the page's requests locally. They leave the installed app untouched.

```
python -m pip install playwright==1.66.1
python -X utf8 -B scripts/ui-smoke.py
```

## Measuring performance

Use the same machine for both versions. The window benchmark loads both versions in one headless Edge
process and uses each version's mock backend. To compare with 0.11.0 from PowerShell, run these commands
at the repository root. The archive contains only the old window and its mock. The checkout stays in place.

```powershell
$baseline = Join-Path $env:TEMP ("kit-baseline-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $baseline | Out-Null
git archive --format=zip --output="$baseline\ui.zip" 2bd8d31 app/ui scripts/ui-mock.js
Expand-Archive -LiteralPath "$baseline\ui.zip" -DestinationPath $baseline
python -X utf8 -B scripts/ui-bench.py --baseline "$baseline\app\ui" --samples 31
```

You can also point `--baseline` at another checkout's `app/ui` directory or omit it to time the
current version alone. Run the two native benchmarks separately with the release profile.

```
cargo test -p kit --release --locked benchmark_macro_import -- --ignored --nocapture
cargo test -p kit-eq --release --locked --test preamp -- --ignored --nocapture
```

The UI script reports median milliseconds from an action through synchronous layout after three warmups.
It disables transitions on both revisions and checks the final results and list geometry. Painting, disk
writes and hardware latency are outside the measurement. The Rust benchmarks time the in-memory macro
merge and EQ calculations against their previous implementations. Both are ignored by normal test runs
because timings depend on machine load. The regular tests cover matching results without timing
thresholds. See the [0.11.0 comparison](performance.md) for workloads, results and limits.

## Releases

Before running `scripts/release.sh`, sign in with `gh auth login` and wait for the push checks on
`main` to pass. The script verifies that the local commit matches `origin/main` and passed CI before
it changes any version files.

Releases are built by GitHub Actions (`.github/workflows/release.yml`). `scripts/release.sh X.Y.Z` takes the list in
`UNRELEASED.md` as the release notes, bumps the version, tags and pushes. CI builds, signs and publishes the
installer, and the in-app updater shows the notes.
