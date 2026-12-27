#!/usr/bin/env python3
"""Build a WinGet submission and a shared Scoop bucket / Homebrew tap."""
import argparse
import hashlib
from pathlib import Path
import re
from string import Template
import tarfile
import zipfile


TEMPLATES = Path(__file__).resolve().parents[1] / "packaging"
TARGETS = {
    "windows": "x86_64-pc-windows-msvc.zip",
    "mac": "aarch64-apple-darwin.tar.gz",
    "linux_arm": "aarch64-unknown-linux-gnu.tar.gz",
    "linux_intel": "x86_64-unknown-linux-gnu.tar.gz",
}
REPO = "https://github.com/bgarcevic/ripbi"
IDENTIFIER = "bgarcevic.ripbi"


def verify(path, expected, version):
    """Check exactly the bytes, top-level directory and commands we publish."""
    with path.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != expected:
        raise ValueError(f"{path.name}: checksum mismatch")
    commands = {f"ripbi-{version}/{exe}" for exe in ("ripbi", "rib")}
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            files = {f.filename.replace("\\", "/") for f in archive.infolist()
                     if not f.is_dir() and f.file_size}
        commands = {name + ".exe" for name in commands}
    else:
        with tarfile.open(path, "r:gz") as archive:
            files = {f.name for f in archive if f.isfile() and f.size and f.mode & 0o111}
    if not commands.issubset(files):
        raise ValueError(f"{path.name}: missing commands {sorted(commands - files)}")


def generate(tag, dist, out):
    if not re.fullmatch(r"v(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}", tag, re.ASCII):
        raise ValueError("expected a stable tag like v1.2.3")
    version = tag[1:]
    sums = {}
    for line in (dist / "sha256sums.txt").read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64})\s+\*?(\S+)", line)
        if not match or match[2] in sums:
            raise ValueError(f"invalid or duplicate checksum line {line!r}")
        sums[match[2]] = match[1].lower()

    fields = {"version": version, "repo": REPO, "id": IDENTIFIER}
    for platform, target in TARGETS.items():
        name = f"ripbi-{version}-{target}"
        if name not in sums:
            raise ValueError(f"missing checksum for {name}")
        verify(dist / name, sums[name], version)
        fields[f"{platform}_url"] = f"{REPO}/releases/download/{tag}/{name}"
        fields[f"{platform}_sha"] = sums[name]
    fields["winget_sha"] = sums[f"ripbi-{version}-{TARGETS['windows']}"].upper()

    winget = Path("manifests/b/bgarcevic/ripbi") / version
    templates = {
        "scoop.json.in": Path("bucket/ripbi.json"),
        "ripbi.rb.in": Path("Formula/ripbi.rb"),
        "winget/version.yaml.in": winget / f"{IDENTIFIER}.yaml",
        "winget/installer.yaml.in": winget / f"{IDENTIFIER}.installer.yaml",
        "winget/locale.yaml.in": winget / f"{IDENTIFIER}.locale.en-US.yaml",
    }
    for source, dest in templates.items():
        template = Template((TEMPLATES / source).read_text(encoding="utf-8"))
        path = out / dest
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(template.substitute(fields), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("--dist", type=Path, default=Path("dist"))
    parser.add_argument("--out", type=Path, default=Path("target/packages"))
    args = parser.parse_args()
    generate(args.tag, args.dist, args.out)
