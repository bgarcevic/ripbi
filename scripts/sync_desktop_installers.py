"""Generate standalone desktop entry points from the corresponding CLI installers."""

import argparse
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    defaults = {
        "sh": ("desktop=0", "desktop=1"),
        "ps1": ("[switch]$Desktop,", "[switch]$Desktop = $true,"),
    }
    for extension, (cli, desktop) in defaults.items():
        source = ROOT / f"install.{extension}"
        target = ROOT / f"install-desktop.{extension}"
        script = source.read_text()
        if script.count(cli) != 1:
            raise SystemExit(f"Cannot locate desktop default in {source.name}")
        script = script.replace(cli, desktop).replace(source.name, target.name)
        # Keep the shebang or PowerShell help block at the start of the file.
        marker = "set -eu" if extension == "sh" else "#Requires"
        notice = f"# Generated from {source.name} by scripts/sync_desktop_installers.py."
        script = script.replace(marker, notice + "\n" + marker, 1)
        if args.check:
            if not target.exists() or target.read_text() != script:
                raise SystemExit(f"Regenerate {target.name} with {Path(__file__).name}")
        else:
            newline = "\r\n" if extension == "ps1" else "\n"
            target.write_bytes(script.replace("\n", newline).encode())


if __name__ == "__main__":
    main()
