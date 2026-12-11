# Unreleased

Changes since the last release. Each fix or feature adds a line here; `scripts/release.sh` turns
this list into the release notes and empties it for the next batch. The notes show as a list in
Settings, so keep each line to one short sentence about what changed for the user.

- The taskbar battery readout no longer leaks a little memory each time it changes, which over weeks could stop it drawing.
- A headset that was already on when kit started no longer shows as off when the first status request goes unanswered.
- The PRO X TKL comes back in kit after being off or out of range, instead of staying "not connected" until kit restarts.
- Importing settings while a change is being saved can no longer freeze kit.
- Clicking Update in Settings and the tray at once starts one download instead of two.
- Home now lets you switch profiles, DPI stages, lighting and EQ, adjust brightness and sidetone, and toggle noise suppression.
- Save a loadout on Home to switch multiple devices together from the window or tray.
- Press Ctrl+K to find a preset, profile, loadout, macro or page.
- Sound can overlay a second EQ curve and show both gains at the pointer.
- Undo and redo changes to EQ, lighting and macro steps with Ctrl+Z and Ctrl+Shift+Z.
- Duplicate macros, see the timing of each step and discard a recording without losing the original.
- Settings now has separate tabs for appearance, backups and diagnostics.
- Closing the window waits for pending edits and warns if a device settings file could not be saved.
