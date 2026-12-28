# Performance compared with kit 0.11.0

These results compare kit 0.11.0 (`2bd8d31`) with the updates through `7ac241a` on one
Windows PC. The tables show the median of the run medians. We ran the window comparisons
three times and the native comparisons six times. Results vary with hardware, load and
the size of the recording or library. The times cover
individual operations. They do not measure startup, end-to-end input latency, device
response time or performance during a game.

## Window

The [UI benchmark](../scripts/ui-bench.py) loaded both versions in the same headless Edge
159.0.4402.78 process for each run. Each used its own mock backend at 1000 × 660. We tested
both run orders and included a run using the files embedded in the release executable.
The script disabled transitions and measured 31 actions after three warmups, from input
through synchronous layout. Painting, IPC and disk writes fall outside that interval.

Navigation starts on Home with the mock mouse, NK65 and headset enabled. The two recordings
alternate key events and 25 ms delays. The search test narrows a list of numbered recordings
by adding a digit to the query, then times restoring the full list separately.

| Operation | 0.11.0 | Updated |
| --- | ---: | ---: |
| Home to mouse profiles | 4.9 ms | 4.6 ms |
| Home to keyboard keys | 7.9 ms | 8.0 ms |
| Home to keyboard lighting | 11.3 ms | 10.8 ms |
| Home to headset sound | 8.3 ms | 5.1 ms |
| Home to diagnostics | 1.9 ms | 1.7 ms |
| Open 20 steps | 7.8 ms | 6.6 ms |
| Edit the first delay in 20 steps | 4.5 ms | 0.5 ms |
| Open 2,000 steps | 471.3 ms | 6.6 ms |
| Edit the first delay in 2,000 steps | 289.1 ms | 0.5 ms |
| Edit EQ gain | 5.3 ms | 1.4 ms |
| Open Quick switch with 10 macros | 7.0 ms | 6.7 ms |
| Filter 10 macros | 0.4 ms | 0.7 ms |
| Show all 10 matches again | 0.9 ms | 1.1 ms |
| Open the last of 10 macros | 3.2 ms | 3.4 ms |
| Open Quick switch with 1,000 macros | 65.5 ms | 6.6 ms |
| Filter 1,000 macros | 17.7 ms | 1.4 ms |
| Show all 1,000 matches again | 56.4 ms | 1.4 ms |
| Open the last of 1,000 macros | 37.8 ms | 3.5 ms |

The step editor builds only the visible rows plus a buffer. A delay edit changes the total and
subsequent timestamps while preserving the focused input. Quick switch filters cached names and
reuses rows. On the small library, filtering and showing all matches took an extra 0.2–0.3 ms.
Differences close to the browser timer's resolution are sensitive to noise.

In a separate stress test, 100 mouse status events arrived before the next animation frame.
Version 0.11.0 called the full render function 100 times on both Home and the macro editor.
The updated window rendered Home once. With the macro editor open, the window refreshed
only the device rail, once. The delay field kept focus. Both versions displayed the final
battery value. This test counts render calls and does not measure frame rate. The
[window smoke test](../scripts/ui-smoke.py) checks the new counts and also checks that a
battery update received during startup reaches the window.

## Native operations

Each release benchmark times the original algorithm and its replacement in the same executable.
Each macro merge run uses five trials with equal shares of matching IDs, duplicate
contents, colliding names and new names. It checks the merged list and every remapped ID.
It excludes file reads, parsing, backup creation and persistence.

| In-memory macro merge | Original | Indexed |
| --- | ---: | ---: |
| 100 local and 100 incoming | 12.179 ms | 0.079 ms |
| 1,000 local and 1,000 incoming | 1,326.962 ms | 0.672 ms |

Timings varied with machine load. In the larger case, the original merge took 1.20 to 1.71 s
and the indexed merge took 0.656 to 0.725 ms across the six runs.

Each automatic preamp run uses nine warmed batches at 96 kHz. The optimized search skips
intervals that cannot contain a higher peak on the original 2,001-point grid. The regression
suite checks 2,000 varied curves across five sample rates with a tolerance of 0.000000001 dB.

| Automatic preamp calculation | Original | Updated |
| --- | ---: | ---: |
| Tony | 1,604.04 µs | 12.32 µs |
| Deep Bass | 2,497.86 µs | 6.21 µs |
| Mixed | 2,803.04 µs | 8.14 µs |

Flat has no active filters, so it bypasses the search entirely. The table covers non-flat curves.
The preamp calculation is one part of an EQ change. Drawing the curve and updating controls
account for much of the window's remaining work. See [development](development.md#measuring-performance)
to repeat both benchmarks.

## Idle audio checks

With the headset enabled and the window closed, kit 0.11.0 scheduled a scan of the Windows
audio endpoints every two seconds. After the initial scan, kit now listens for changes and
schedules a fallback scan every five minutes. With working notifications and no changes or
errors, that reduces the scheduled scans from about 150 to one per five minutes. This count
comes from the [scheduler and its tests](../app/src-tauri/src/headset/audio.rs). It does
not measure total CPU use.

If notifications fail, kit retries after two seconds. The open window can also check the
audio processor's health without enumerating endpoints. Disabling the headset stops both
timers.
