# Unreleased

Changes since the last release. Each fix or feature adds a line here; `scripts/release.sh` turns
this list into the release notes and empties it for the next batch. The notes show as a list in
Settings, so keep each line to one short sentence about what changed for the user.

- Switch profiles, DPI stages, lighting and EQ directly from the redesigned Home screen.
- Adjust brightness, sidetone and noise suppression without leaving Home.
- Save a loadout to switch several devices together from Home or the tray.
- Press Ctrl+K to find a profile, preset, loadout, macro or page.
- Compare two EQ curves and see both gains at the pointer without changing what you hear.
- Undo and redo changes to EQ, lighting and macro steps with Ctrl+Z and Ctrl+Shift+Z.
- Duplicate macros, see the timing of each step and discard a recording without losing the original.
- Settings now has separate tabs for appearance, backups and diagnostics.
- kit finishes saving edits before closing the window and warns if a save fails.
- Importing settings while a change is being saved no longer freezes kit.
- The PRO X TKL reconnects after being turned off or going out of range.
- kit retries the headset status check if the base station misses the first request at startup.
- Fixed a memory leak that could make the taskbar battery display disappear after weeks of use.
- Clicking Update in Settings and the tray at the same time starts only one download.
- Updated the libraries kit uses to process JSON, URLs and cookies.
