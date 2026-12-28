# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users
The owner, a PC gamer on Windows 11 with a white Logitech PRO X Superlight (original, Lightspeed receiver), a white SteelSeries Arctis Nova 5 headset and an NK65 Milkshake Edition keyboard (VIA firmware); and the owner's brother, with the black mouse and headset and a Logitech PRO X TKL LIGHTSPEED keyboard. A first-run setup picks which devices (and colors) are on the PC. Opens the app in a mix of ways: occasional set-up sessions (profiles, macros, EQ presets), and frequent quick checks of battery or a quick switch. Day-to-day switching mostly happens from global hotkeys, a side button or the tray, without the window.

## Product Purpose
kit replaces Logitech G HUB, SteelSeries GG / Sonar and the VIA web app. It talks directly to the mouse, keyboard and headset, and stays small when the window is closed. Settings should survive sleep, wake and reboots. A quick switch should take only a few seconds, even mid-game.

## Positioning
A personal desktop utility for the two setups above. No accounts or virtual audio devices. The EQ and mic effects run on the headset’s real Windows audio endpoints and keep working when kit is closed.

## Operating Context
- Tauri 2 desktop app, frameless window with a custom title bar and plain HTML/CSS/JS. Window 1240x800, minimum 1000x660. Maximize and F11 full screen work.
- Home offers per-device switches and loadouts that recall several profile and preset selections together. Ctrl+K searches selections, temporary DPI stages, pages and macros. Loadouts and their optional global shortcuts belong to this PC and appear in the tray.
- The macro editor shows elapsed time and lets users jump to a step with Ctrl+G in recordings longer than 20 steps. Users can cancel a test before playback or stop all macros running through kit from the tray.
- Animated lighting previews can be paused independently of the physical keyboard. They stop moving when the window loses focus or Windows requests reduced motion.
- Closing the window destroys the webview. The app lives in the system tray. Window close, tray Quit and installing an update wait for pending edits to save.
- Used at a gaming desk, often at night, often while a game is running.

## Capabilities and Constraints
- Mouse: unlimited user profiles (manual switching only: tray, per-profile hotkey, next-profile hotkey, side button; no per-app switching). Up to 5 DPI stages per profile (100-25600, step 50) with a default stage; report rate 125/250/500/1000 Hz. Only the two side buttons (Back/Forward) are rebindable: default, disabled, key combination, macro, DPI shift (held), cycle DPI, next profile, switch to profile. Macros: record keys and clicks with timing, edit steps, play once (with repeat) / while held / toggle. Status: connected / asleep / receiver not found, battery, charging.
- Headset: 10-band parametric EQ (peak, low/high shelf, low/high pass; ±10 dB; Q 0.2-10) plus Sonar's Bass, Voice and Treble sliders per preset (±12 dB, 0.1 dB steps), with three presets (Flat, Tony Preset, Deep Bass) measured from Sonar, live drag preview. It runs in kit's EQ APO, the endpoint effect on the headset output (floating point, Sonar's filters as designed at 96 kHz, Auto or no preamp, lookahead limiter with a hold; one UAC prompt to install); the headset's own EQ is kept flat. Status comes from the headset's own pushed reports, asked for only when it connects. Mic noise suppression (DeepFilterNet 3 system-effect APO on the real mic endpoint, model on a worker thread, ~50 ms latency, 80 Hz high-pass; one UAC prompt to install, and again to update after a kit release that changes it) with strength % as an attenuation limit. Mic test: record a sample of up to 15 s and play it back, or listen live, always read from the real mic after noise suppression and played on the headset's own output; the sample stays in memory until the window closes. Mic volume 0-15, sidetone 0-10, mute LED off/low/medium/high, auto-off timer, volume limiter. Keeps the headset as the Windows default device. Warns when SteelSeries Sonar holds the defaults. Single output only (no Game/Chat/Media split).
- Keyboard (NK65): unlimited key profiles (each a full keymap, Base and Fn keys; kit keeps them all and the board holds the active one; manual switching only: tray, per-profile hotkey, next-profile hotkey, a key on the board), onboard macros, lighting (effect, colors, brightness, speed, indicators) with saved presets; kit macros on keys either stored on the board or run by kit. Lights out while the PC is locked, asleep or has its displays off (Device page switch, on by default; nothing stored, so a power cut brings the lighting back). (PRO X TKL): zone effects and per-key paint, battery, idle lights-off, kit-handled key bindings.
- App settings cover first-run setup (devices, colors, vendor-app check, startup), launch at startup, taskbar battery readings (on by default), config file paths and the noise suppression log. Export device settings to one JSON file. Import per device with Replace or Add (new items only, without shortcuts). kit keeps the last five `before-import-<time>.json` snapshots. Keyboard settings need the same model. Add checks for conflicting keyboard macro and profile slots before any writes. The theme and device choices stay on this PC.
- No on-screen popups or notifications. A device at 15% battery or less that isn't charging turns the tray icon's dot red and is named in the tooltip.

## Brand Commitments
- Name: **kit** (lowercase).
- Dark theme (confirmed by the user).
- Kept from the old apps by the user's choice: the top-down mouse drawing with labelled callout lines to each button; the drag-to-edit EQ graph with its band strip.
- Navigation: G HUB-style home screen with photos of both devices, plus a slim rail of device thumbnails for one-click switching.
- The old lightswitch/headroom look (near-black, violet-to-blue gradient with glows, tracked uppercase labels) felt generic to the user and is being replaced.

## Evidence on Hand
- Real device data comes live from the hardware (battery, DPI, rate, EQ). The user's own profiles, macros (e.g. "678 - valheim") and presets ("Main", "opus5.5", "Footsteps", "Voice", ...) live in their config.
- Product photos: white and black PRO X Superlight and Arctis Nova 5, black PRO X TKL (manufacturers' sites), NK65 Milkshake (Oblotzky, background removed); provenance next to each in app/ui/img.

## Product Principles
1. Out of the way: tiny when closed, no popups, nothing to babysit.
2. Hardware truth first: show what the device is actually doing (live DPI, battery, what the headset is playing).
3. Every setting one click from the device it belongs to.
4. Reliability over features: skip anything the vendors did badly rather than half-doing it.
