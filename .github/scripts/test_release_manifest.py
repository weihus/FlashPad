import base64
import subprocess
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from release_manifest import assert_newer, expected_assets, manifest_for, verify_payloads


class ReleaseManifestTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name)
        self.tag = "v1.2.0"
        self.url = "https://example.test/flashpad"
        ordinary, update_assets = expected_assets("1.2.0")
        self.signatures = {f"{name}.sig" for name in update_assets.values()}
        self.release = {
            "tag_name": self.tag,
            "draft": True,
            "prerelease": False,
            "assets": [{"name": name, "size": 100, "state": "uploaded"} for name in ordinary | self.signatures],
        }
        for name in self.signatures:
            (self.path / name).write_bytes(base64.b64encode(b"test signature"))

    def manifest(self):
        return manifest_for(self.tag, self.release, self.path, self.url, "2026-12-23T00:00:00Z")

    def test_maps_all_supported_installers(self):
        manifest = self.manifest()
        self.assertEqual(manifest["version"], "1.2.0")
        targets = manifest["platforms"]
        self.assertEqual(len(targets), 5)
        self.assertTrue(targets["windows-x86_64-msi"]["url"].endswith(".msi"))
        self.assertTrue(targets["windows-x86_64-nsis"]["url"].endswith("-setup.exe"))
        self.assertTrue(targets["linux-x86_64-appimage"]["url"].endswith(".AppImage"))
        for target in targets.values():
            self.assertIn("/releases/download/v1.2.0/", target["url"])

    def test_rejects_partial_upload(self):
        self.release["assets"][0]["state"] = "starter"
        with self.assertRaisesRegex(ValueError, "missing uploaded assets"):
            self.manifest()

    def test_rejects_missing_windows_signature(self):
        self.release["assets"] = [asset for asset in self.release["assets"]
                                  if not asset["name"].endswith(".msi.sig")]
        with self.assertRaisesRegex(ValueError, "msi.sig"):
            self.manifest()

    def test_prerelease_has_no_stable_manifest(self):
        self.tag = "v1.2.0-rc.1"
        self.release.update(tag_name=self.tag, prerelease=True)
        self.release["assets"] = [asset for asset in self.release["assets"]
                                  if not asset["name"].endswith(".sig")]
        self.assertIsNone(self.manifest())

    def test_does_not_republish_or_downgrade(self):
        self.release["draft"] = False
        with self.assertRaisesRegex(ValueError, "unpublished draft"):
            self.manifest()
        assert_newer("v1.10.0", "v1.9.0")
        for latest in ("v1.2.0", "v2.0.0"):
            with self.assertRaisesRegex(ValueError, "not newer"):
                assert_newer("v1.2.0", latest)

    def test_verifier_must_succeed_and_confirm_the_version(self):
        key = base64.b64encode(b"test public key").decode()
        manifest = self.manifest()
        calls = []

        def verified(command, **kwargs):
            calls.append(command)
            self.assertTrue(kwargs["check"])
            return SimpleNamespace(stdout="timestamp:1\tfile:bundle\tversion:1.2.0\n")

        verify_payloads(manifest, self.path, key, run=verified)
        self.assertEqual(len(calls), 5)

        def mismatch(*args, **kwargs):
            return SimpleNamespace(stdout="timestamp:1\tfile:bundle\tversion:1.1.0\n")

        with self.assertRaisesRegex(ValueError, "incorrect signed version"):
            verify_payloads(manifest, self.path, key, run=mismatch)

        def failed(command, **kwargs):
            raise subprocess.CalledProcessError(1, command)

        with self.assertRaises(subprocess.CalledProcessError):
            verify_payloads(manifest, self.path, key, run=failed)


if __name__ == "__main__":
    unittest.main()
