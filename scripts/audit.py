"""Audit the complete lockfile, checking the Windows build before any target-specific exception."""
import json
import subprocess


def audit_command(packages):
    command = ["cargo", "audit"]
    # The single-instance plugin uses zbus 5 on Linux and windows-sys on Windows.
    # RUSTSEC-2026-0724 is fixed in zbus 6.9. Remove this exception once the
    # plugin upgrades. Never apply it if zbus reaches the Windows build.
    if {"kit", "tauri-plugin-single-instance"} <= packages and "zbus" not in packages:
        command.extend(["--ignore", "RUSTSEC-2026-0724"])
    return command


if __name__ == "__main__":
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--all-features", "--format-version", "1",
        "--filter-platform", "x86_64-pc-windows-msvc",
    ]))
    command = audit_command({package["name"] for package in metadata["packages"]})
    print(" ".join(command), flush=True)
    raise SystemExit(subprocess.call(command))
