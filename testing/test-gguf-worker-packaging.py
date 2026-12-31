#!/usr/bin/env python3
"""Exercise the 2.0 single-binary packaging, upgrade cleanup, and install gates.

No root, installed Voxtype, model downloads, or native compilation required.
Run: python3 testing/test-gguf-worker-packaging.py
"""

from pathlib import Path
import os
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]

COMPANION_LIB_BINARIES = (
    "voxtype-osd",
    "voxtype-osd-gtk4",
    "voxtype-osd-quickshell",
    "voxtype-meetings-gtk4",
    "meeting-speaker-host",
)

COMPANION_BIN_ENTRIES = (
    "voxtype-osd",
    "voxtype-audio-bridge",
    "voxtype-configure-launcher",
)


class SingleBinaryPackagingTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def install(self, relative, content="#!/bin/sh\nexit 0\n", executable=True):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
        path.chmod(0o755 if executable else 0o644)
        return path

    def check_layout(self):
        source = (ROOT / "testing/test-install.sh").read_text()
        start = source.index("test_single_binary_layout() {")
        end = source.index("\n}\n", start) + 3
        function = source[start:end]
        env = dict(os.environ, VOXTYPE_ROOT=str(self.root))
        result = subprocess.run(
            [
                "bash",
                "-c",
                "log_pass() { :; }; log_fail() { echo \"$1\" >&2; };\n"
                + function
                + "\ntest_single_binary_layout",
            ],
            capture_output=True,
            text=True,
            env=env,
            check=False,
        )
        return result.returncode, result.stderr

    def run_package_postinstall_cleanup(self):
        source = (ROOT / "scripts/package.sh").read_text()
        start = source.index("cat > \"$STAGING/postinstall.sh\" << 'POSTINST'")
        block_start = source.index("for dir in /usr/lib/voxtype /usr/lib64/voxtype; do", start)
        block_end = source.index("rm -f /run/voxtype-backend-upgrade", block_start) + len(
            "rm -f /run/voxtype-backend-upgrade"
        )
        snippet = (
            source[block_start:block_end]
            .replace("/usr/", f"{self.root}/usr/")
            .replace("/run/", f"{self.root}/run/")
        )
        (self.root / "run").mkdir(parents=True, exist_ok=True)
        return subprocess.run(
            ["sh", "-ec", snippet],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_clean_single_binary_with_companions_passes(self):
        self.install("usr/bin/voxtype", content="\x7fELF-2.0")
        for name in COMPANION_LIB_BINARIES:
            self.install(f"usr/lib/voxtype/{name}")
        for name in COMPANION_BIN_ENTRIES:
            self.install(f"usr/bin/{name}")
        code, stderr = self.check_layout()
        self.assertEqual(code, 0, stderr)

    def test_legacy_variant_or_worker_is_rejected(self):
        for stale in (
            "usr/lib/voxtype/voxtype-gguf-worker",
            "usr/lib/voxtype/voxtype-gguf-worker-vulkan",
            "usr/lib/voxtype/voxtype-avx2",
            "usr/lib/voxtype/voxtype-onnx-avx2",
            "usr/bin/voxtype-gguf-worker",
        ):
            with self.subTest(stale=stale):
                tmp = tempfile.TemporaryDirectory()
                self.addCleanup(tmp.cleanup)
                orig_root = self.root
                self.root = Path(tmp.name)
                try:
                    self.install("usr/bin/voxtype", content="\x7fELF-2.0")
                    self.install(stale)
                    code, _ = self.check_layout()
                    self.assertNotEqual(code, 0, stale)
                finally:
                    self.root = orig_root

    def test_legacy_wrapper_shim_at_usr_bin_is_rejected(self):
        self.install(
            "usr/bin/voxtype",
            content="#!/bin/sh\nexec /usr/lib/voxtype/voxtype-vulkan \"$@\"\n",
        )
        code, _ = self.check_layout()
        self.assertNotEqual(code, 0)

    def test_package_postinstall_cleans_1x_artifacts_and_preserves_companions(self):
        self.install("usr/bin/voxtype", content="\x7fELF-2.0")
        for name in COMPANION_LIB_BINARIES:
            self.install(f"usr/lib/voxtype/{name}")
        for name in COMPANION_BIN_ENTRIES:
            self.install(f"usr/bin/{name}")

        legacy_files = [
            "usr/lib/voxtype/voxtype-avx2",
            "usr/lib/voxtype/voxtype-avx512",
            "usr/lib/voxtype/voxtype-vulkan",
            "usr/lib/voxtype/voxtype-baseline",
            "usr/lib/voxtype/voxtype-native",
            "usr/lib/voxtype/voxtype-wrapper.sh",
            "usr/lib/voxtype/voxtype-onnx-avx2",
            "usr/lib/voxtype/voxtype-gguf-worker",
            "usr/lib/voxtype/voxtype-gguf-worker-vulkan",
            "usr/lib/voxtype/package-variants",
            "run/voxtype-backend-upgrade",
        ]
        for rel in legacy_files:
            self.install(rel)
        for subdir in ("cuda-12", "cuda-13", "migraphx"):
            self.install(f"usr/lib/voxtype/{subdir}/voxtype-onnx-{subdir}")

        result = self.run_package_postinstall_cleanup()
        self.assertEqual(result.returncode, 0, result.stderr)

        for rel in legacy_files:
            self.assertFalse((self.root / rel).exists(), f"stale artifact survived: {rel}")
        for subdir in ("cuda-12", "cuda-13", "migraphx"):
            self.assertFalse(
                (self.root / f"usr/lib/voxtype/{subdir}").exists(),
                f"stale subdir survived: {subdir}",
            )

        self.assertTrue((self.root / "usr/bin/voxtype").is_file())
        for name in COMPANION_LIB_BINARIES:
            self.assertTrue((self.root / f"usr/lib/voxtype/{name}").is_file(), name)
        for name in COMPANION_BIN_ENTRIES:
            self.assertTrue((self.root / f"usr/bin/{name}").is_file(), name)

        code, stderr = self.check_layout()
        self.assertEqual(code, 0, stderr)

    def test_v2_dockerfiles_build_unified_single_binary(self):
        for name in ("Dockerfile.x86_64", "Dockerfile.aarch64"):
            with self.subTest(name):
                text = (ROOT / name).read_text()
                self.assertIn("cargo build --release --locked", text)
                self.assertNotIn("-p voxtype-gguf-worker", text)
                self.assertNotIn("verify-gguf-companion.sh", text)

    def test_package_sh_stages_single_binary_and_companions(self):
        text = (ROOT / "scripts/package.sh").read_text()
        self.assertIn('install -Dm755 "$BINARY_PATH" "$STAGING/usr/bin/voxtype"', text)
        for companion in ("osd", "osd-gtk4", "meetings-gtk4", "osd-quickshell", "audio-bridge"):
            self.assertIn(f"install_companion_binary {companion}", text)
        self.assertNotIn("install_gguf_worker", text)
        self.assertNotIn("install_onnx_gpu_variant", text)


if __name__ == "__main__":
    unittest.main(verbosity=2)
