"""Exercise package generation without a network, publisher or platform SDK."""
import hashlib
from io import BytesIO
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
import zipfile

from package_managers import generate, TARGETS


class PackageTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dist = Path(temp.name)
        self.out = self.dist / "packaging"
        self.sums = self.dist / "sha256sums.txt"
        self.write_release("1.2.3")

    def write_release(self, version, commands=("ripbi", "rib")):
        self.hashes = {}
        for platform, target in TARGETS.items():
            path = self.dist / f"ripbi-{version}-{target}"
            if platform == "windows":
                with zipfile.ZipFile(path, "w") as archive:
                    for command in commands:
                        archive.writestr(f"ripbi-{version}/{command}.exe", b"fixture")
                self.windows = path
            else:
                with tarfile.open(path, "w:gz") as archive:
                    for command in commands:
                        item = tarfile.TarInfo(f"ripbi-{version}/{command}")
                        data = platform.encode()
                        item.size = len(data)
                        item.mode = 0o755
                        archive.addfile(item, BytesIO(data))
            self.hashes[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
        self.sums.write_text(
            "".join(f"{digest}  {name}\n" for name, digest in self.hashes.items())
            + "0" * 64 + "  ripbi-desktop-other.zip\n", encoding="utf-8"
        )

    def test_release_contains_one_manifest_per_manager_and_both_aliases(self):
        generate("v1.2.3", self.dist, self.out)
        manifests = self.out / "manifests/b/bgarcevic/ripbi/1.2.3"
        self.assertEqual(len(list(manifests.glob("*.yaml"))), 3)
        for file in manifests.glob("*.yaml"):
            text = file.read_text()
            self.assertIn("PackageIdentifier: bgarcevic.ripbi\nPackageVersion: 1.2.3", text)
        installer = (manifests / "bgarcevic.ripbi.installer.yaml").read_text()
        scoop = json.loads((self.out / "bucket/ripbi.json").read_text())
        self.assertEqual(scoop["version"], "1.2.3")
        self.assertEqual(scoop["extract_dir"], "ripbi-1.2.3")
        self.assertEqual(scoop["bin"], ["ripbi.exe", "rib.exe"])
        for exe in scoop["bin"]:
            self.assertIn(f"RelativeFilePath: ripbi-1.2.3\\{exe}\n", installer)
            self.assertIn(f"PortableCommandAlias: {Path(exe).stem}\n", installer)
        source = scoop["architecture"]["64bit"]
        self.assertIn("InstallerUrl: " + source["url"], installer)
        self.assertIn("InstallerSha256: " + source["hash"].upper(), installer)
        self.assertEqual(source["hash"], self.hashes[self.windows.name])
        formula = (self.out / "Formula/ripbi.rb").read_text()
        self.assertIn('bin.install "ripbi", "rib"', formula)
        for name, digest in self.hashes.items():
            if name.endswith(".tar.gz"):
                self.assertIn(f'/v1.2.3/{name}"', formula)
                self.assertIn(f'sha256 "{digest}"', formula)
        self.assertNotIn("desktop", installer + formula + json.dumps(scoop))

    def test_automatic_bump_uses_only_new_assets(self):
        generate("v1.2.3", self.dist, self.out)
        self.write_release("1.2.4")
        generate("v1.2.4", self.dist, self.out)
        for path in ["bucket/ripbi.json", "Formula/ripbi.rb",
                     "manifests/b/bgarcevic/ripbi/1.2.4/bgarcevic.ripbi.installer.yaml"]:
            data = (self.out / path).read_text()
            self.assertIn("/download/v1.2.4/ripbi-1.2.4-", data)
            self.assertNotIn("1.2.3", data)

    def test_missing_or_duplicate_checksum(self):
        sums = self.sums.read_text()
        for bad in [sums + sums, "\n".join(sums.splitlines()[1:])]:
            self.sums.write_text(bad)
            with self.assertRaises(ValueError):
                generate("v1.2.3", self.dist, self.out)
            self.assertFalse(self.out.exists())

    def test_changed_archive(self):
        self.windows.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            generate("v1.2.3", self.dist, self.out)
        self.assertFalse(self.out.exists())

    def test_missing_alias(self):
        self.write_release("1.2.3", commands=("ripbi",))
        with self.assertRaisesRegex(ValueError, "missing commands"):
            generate("v1.2.3", self.dist, self.out)
        self.assertFalse(self.out.exists())

    def test_stable_tags_only(self):
        for tag in ["v1.2", "v1.2.3-beta", "main", "v01.2.3", "v1.2.3/../"]:
            with self.assertRaisesRegex(ValueError, "stable tag"):
                generate(tag, self.dist, self.out)
