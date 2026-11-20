"""The extension asks for the minimum and ships nothing remote.

Store review reads the manifest first, and so do users deciding whether to
trust an extension that sees meeting pages. These checks fail when a
permission, origin or remote-code path creeps in.
"""

import base64
import hashlib
import json
import re
import struct
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXT = ROOT / "extension"
MANIFEST = json.loads((EXT / "manifest.json").read_text())
DEV_ID = "objooogogofibigdcmeonejabaiahmoo"
ORIGINS = ["https://app.zoom.us/*", "https://meet.google.com/*"]


def extension_id(key_b64: str) -> str:
    digest = hashlib.sha256(base64.b64decode(key_b64)).hexdigest()[:32]
    return "".join(chr(ord("a") + int(c, 16)) for c in digest)


def png_size(path: Path):
    data = path.read_bytes()[:24]
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"{path} is not a PNG"
    return struct.unpack(">II", data[16:24])


class ManifestTest(unittest.TestCase):
    def test_permissions_are_exactly_the_minimal_set(self):
        self.assertEqual(MANIFEST["permissions"], ["nativeMessaging"])
        self.assertEqual(sorted(MANIFEST["host_permissions"]), sorted(ORIGINS))
        for field in ("optional_permissions", "optional_host_permissions"):
            self.assertNotIn(field, MANIFEST)

    def test_content_scripts_stay_inside_the_host_permissions(self):
        matches = {m for cs in MANIFEST["content_scripts"] for m in cs["matches"]}
        self.assertEqual(matches, set(ORIGINS))
        self.assertNotIn("exclude_matches", json.dumps(MANIFEST))

    def test_nothing_opens_the_extension_to_pages_or_loosens_its_policy(self):
        for field in ("externally_connectable", "web_accessible_resources", "content_security_policy",
                      "sandbox", "update_url", "chrome_url_overrides", "declarative_net_request"):
            self.assertNotIn(field, MANIFEST, field)

    def test_manifest_v3_with_a_store_safe_version(self):
        self.assertEqual(MANIFEST["manifest_version"], 3)
        self.assertRegex(MANIFEST["version"], r"^\d+(\.\d+){0,3}$")
        self.assertLessEqual(len(MANIFEST["name"]), 75)
        self.assertLessEqual(len(MANIFEST["description"]), 132)

    def test_key_pins_the_development_id(self):
        self.assertEqual(extension_id(MANIFEST["key"]), DEV_ID)

    def test_every_referenced_file_exists(self):
        files = [MANIFEST["background"]["service_worker"], MANIFEST["options_ui"]["page"]]
        files += [js for cs in MANIFEST["content_scripts"] for js in cs["js"]]
        files += list(MANIFEST["icons"].values()) + list(MANIFEST["action"]["default_icon"].values())
        for f in files:
            self.assertTrue((EXT / f).is_file(), f)

    def test_icons_have_their_declared_sizes(self):
        for size, rel in MANIFEST["icons"].items():
            self.assertEqual(png_size(EXT / rel), (int(size), int(size)), rel)
        self.assertEqual(set(MANIFEST["icons"]), {"16", "32", "48", "128"})

    def test_no_remote_code_and_no_network(self):
        # Every script is a local file, and none reaches the network or
        # evaluates strings as code.
        forbidden = re.compile(r"\b(fetch|XMLHttpRequest|WebSocket|EventSource|importScripts|eval|"
                               r"sendBeacon)\s*\(|new\s+Function\s*\(|\bimport\s*\(")
        for js in EXT.rglob("*.js"):
            text = js.read_text()
            self.assertIsNone(forbidden.search(text), f"{js.name}: {forbidden.search(text)}")
        for page in EXT.rglob("*.html"):
            text = page.read_text()
            self.assertNotRegex(text, r"<script[^>]+src=[\"']https?:", page.name)
            self.assertNotRegex(text, r"<link[^>]+href=[\"']https?:", page.name)
            self.assertNotRegex(text, r"<script>(?!\s*</script>)", f"{page.name}: inline script")
        # URLs in scripts are only the two meeting origins' match patterns.
        for js in EXT.rglob("*.js"):
            for url in re.findall(r"https?://[^\s'\"`)]+", js.read_text()):
                self.assertIn(url, ORIGINS, f"{js.name} names {url}")

    def test_native_host_is_the_voxtype_one(self):
        self.assertIn("'io.voxtype.meeting_speaker'", (EXT / "background.js").read_text())

    def test_meet_events_say_google_meet(self):
        text = (EXT / "content" / "content.js").read_text()
        self.assertIn("'google-meet'", text)
        self.assertIn("'zoom-web'", text)


class StoreZipTest(unittest.TestCase):
    def test_zip_drops_the_key_and_ships_only_the_extension(self):
        with tempfile.TemporaryDirectory() as d:
            out = subprocess.run([str(ROOT / "scripts" / "build-zip.sh"), "--out", d],
                                 capture_output=True, text=True, check=True).stdout.strip()
            with zipfile.ZipFile(out) as z:
                names = set(z.namelist())
                manifest = json.loads(z.read("manifest.json"))
        self.assertNotIn("key", manifest)
        self.assertEqual({k: v for k, v in MANIFEST.items() if k != "key"}, manifest)
        shipped = {str(p.relative_to(EXT)) for p in EXT.rglob("*") if p.is_file()}
        self.assertEqual(names, shipped)
        self.assertTrue(out.endswith(f"voxtype-meeting-speakers-{MANIFEST['version']}.zip"))


if __name__ == "__main__":
    unittest.main()
