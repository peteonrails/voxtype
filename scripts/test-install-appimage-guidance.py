#!/usr/bin/env python3
"""Guard 2.0 AppImage and Silverblue/atomic installation & troubleshooting guidance.

Run with: python3 scripts/test-install-appimage-guidance.py
This checks documentation only; it never downloads or executes Voxtype.
"""
from pathlib import Path
import re
import unittest


REMOVED_VARIANT_TAGS = (
    "-onnx",
    "-avx2",
    "-avx512",
    "-cuda",
    "-migraphx",
    "-rocm",
    "-baseline",
)


class AppImageGuidanceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(__file__).resolve().parents[1]
        cargo = (root / "Cargo.toml").read_text()
        match = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.MULTILINE)
        assert match is not None, "could not read version from Cargo.toml"
        cls.version = match.group(1)
        cls.guide = (root / "docs/INSTALL.md").read_text()
        cls.section = cls.guide.split("### AppImage\n", 1)[1].split("\n### ", 1)[0]
        cls.troubleshooting = (root / "docs/TROUBLESHOOTING.md").read_text()

    def test_quick_install_lists_2_0_appimages(self):
        summary = re.search(r"^- \*\*AppImage[^*]*\*\* (.+)$", self.guide, re.MULTILINE)
        self.assertIsNotNone(summary)
        assert summary is not None
        line = summary.group(1)
        self.assertNotIn("not currently published", line)
        self.assertIn(f"voxtype-{self.version}-x86_64.AppImage", line)
        self.assertIn(f"voxtype-{self.version}-aarch64.AppImage", line)
        self.assertIn("[AppImage](#appimage)", line)

    def test_section_documents_2_0_single_binary_downloads_and_verification(self):
        self.assertNotIn("AppImage builds are not currently published", self.section)
        self.assertIn(
            f"https://github.com/peteonrails/voxtype/releases/download/v{self.version}/voxtype-{self.version}-x86_64.AppImage",
            self.section,
        )
        self.assertIn(
            f"https://github.com/peteonrails/voxtype/releases/download/v{self.version}/voxtype-{self.version}-aarch64.AppImage",
            self.section,
        )
        self.assertIn("gpg --verify", self.section)
        self.assertIn("SHA256SUMS.txt.asc", self.section)
        self.assertIn(".AppImage.asc", self.section)
        self.assertIn("sha256sum", self.section)
        self.assertIn("~/.local/bin", self.section)
        self.assertIn("Gear Lever", self.section)
        self.assertIn(".zsync", self.section)

    def test_silverblue_atomic_quickstart_present(self):
        self.assertIn("#### Fedora Silverblue / Bluefin / Bazzite / Aurora", self.section)
        silverblue = self.section.split("#### Fedora Silverblue / Bluefin / Bazzite / Aurora\n", 1)[1]
        for expected in (
            "~/.local/bin/voxtype.AppImage",
            "restorecon",
            'driver_order = ["portal"]',
            "voxtype record toggle",
            "voxtype setup systemd",
            "nss-altfiles",
        ):
            self.assertIn(expected, silverblue)

    def test_no_removed_1x_variant_names_in_appimage_filenames(self):
        self.assertNotIn("AppImage variants ship", self.guide)
        appimage_names = re.findall(r"[A-Za-z0-9_.*-]+\.AppImage(?:\.zsync|\.asc)?", self.guide + "\n" + self.troubleshooting)
        self.assertTrue(appimage_names, "expected at least one .AppImage filename")
        for name in appimage_names:
            lowered = name.lower()
            for tag in REMOVED_VARIANT_TAGS:
                self.assertNotIn(
                    tag,
                    lowered,
                    f"removed 1.x variant tag {tag!r} found in AppImage filename {name!r}",
                )

    def test_troubleshooting_covers_silverblue_and_appimage_issues(self):
        for expected in (
            "203/EXEC",
            "restorecon",
            "fuse3",
            "libfuse.so.2",
            "portal-restore.token",
            "nss-altfiles",
            "/usr/lib/group",
            "/etc/group",
        ):
            self.assertIn(expected, self.troubleshooting)


if __name__ == "__main__":
    unittest.main()
