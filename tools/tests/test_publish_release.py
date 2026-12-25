"""Release retries use the original image and assets, including after partial uploads."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools import publish_release as publisher


class PublicationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        dist = self.root / "dist"
        dist.mkdir()
        (dist / "install.sh").write_bytes(b"installer")
        (dist / "atelier-preview.vsix").write_bytes(b"extension")
        (dist / "SHA256SUMS").write_text(
            publisher.digest(b"installer")[7:]
            + "  install.sh\n"
            + publisher.digest(b"extension")[7:]
            + "  atelier-preview.vsix\n"
        )
        self.env = {
            "COMMIT": "abc",
            "VERSION": "0.3.0",
            "DIGEST": "sha256:image",
            "IMAGE": "ghcr.io/example/atelier",
            "GITHUB_REPOSITORY": "example/atelier",
            "GITHUB_RUN_ID": "42",
            "CHECKSUMS": publisher.digest((dist / "SHA256SUMS").read_bytes())[7:],
        }
        self.version = "docker://" + self.env["IMAGE"] + ":0.3.0"
        self.latest = "docker://" + self.env["IMAGE"] + ":latest"
        self.images = {
            f"oci-archive:{self.root / 'image.tar'}": self.env["DIGEST"],
            self.latest: "sha256:previous",
        }
        self.state = {"ref": None, "release": None}
        self.assets = {}
        self.fail_at = None
        self.copies = []
        for obj, attr, replacement in [
            (publisher, "image_digest", self.images.get),
            (publisher, "release_state", lambda *args: self.state),
            (publisher, "output", self.output),
            (publisher.subprocess, "run", self.copy),
        ]:
            mock = patch.object(obj, attr, replacement)
            mock.start()
            self.addCleanup(mock.stop)

    def copy(self, command, **kwargs):
        self.assertEqual(command[:3], ["skopeo", "copy", "--preserve-digests"])
        destination = command[-1]
        if destination == self.latest:
            self.assertFalse(self.state["release"]["draft"])
        self.images[destination] = self.env["DIGEST"]
        self.copies.append(destination)

    def output(self, *args):
        import json

        if args[:2] == ("gh", "api"):
            if "git/ref/heads/master" in args[2]:
                return self.env["COMMIT"].encode()
            self.assertIn("/assets?", args[2])
            return json.dumps(list(self.assets.values())).encode()
        operation = args[2]
        if operation == "create":
            if self.fail_at == "create":
                raise RuntimeError("interrupted before draft")
            self.state["release"] = {
                "id": 1,
                "body": Path(args[-1]).read_text(),
                "target_commitish": self.env["COMMIT"],
                "draft": True,
            }
        elif operation == "upload":
            path = Path(args[4])
            self.assertNotIn(path.name, self.assets)
            self.assets[path.name] = {
                "name": path.name,
                "state": "uploaded",
                "digest": publisher.digest(path.read_bytes()),
            }
            if self.fail_at == "upload":
                raise RuntimeError("interrupted after upload")
        elif operation == "edit":
            self.state["ref"] = self.env["COMMIT"]
            self.state["release"]["draft"] = False
        else:
            self.fail(f"unexpected command {args}")
        return b""

    def test_resume_after_image_and_asset_upload(self):
        for failure in ["create", "upload"]:
            self.fail_at = failure
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                publisher.publish(self.root, self.env)
            self.assertEqual(self.copies, [self.version])
            self.assertEqual(self.images[self.latest], "sha256:previous")
        self.fail_at = None
        publisher.publish(self.root, self.env)
        publisher.publish(self.root, self.env)
        self.assertEqual(self.copies, [self.version, self.latest])
        self.assertEqual(
            set(self.assets), {"SHA256SUMS", "install.sh", "atelier-preview.vsix"}
        )
        self.assertIn(
            "/releases/download/v0.3.0/atelier-preview.vsix",
            self.state["release"]["body"],
        )

    def test_modified_vsix_blocks_publication_before_copying_the_image(self):
        (self.root / "dist/atelier-preview.vsix").write_bytes(b"replaced")
        with self.assertRaisesRegex(RuntimeError, "atelier-preview.vsix differs"):
            publisher.publish(self.root, self.env)
        self.assertEqual(self.copies, [])
        self.assertIsNone(self.state["release"])

    def test_conflicts_leave_existing_version_and_assets_untouched(self):
        self.images[self.version] = "sha256:other"
        with self.assertRaisesRegex(RuntimeError, "already points"):
            publisher.publish(self.root, self.env)
        self.assertIsNone(self.state["release"])
        del self.images[self.version]
        self.fail_at = "upload"
        with self.assertRaisesRegex(RuntimeError, "interrupted"):
            publisher.publish(self.root, self.env)
        self.assets["SHA256SUMS"]["digest"] = "sha256:other"
        with self.assertRaisesRegex(RuntimeError, "differs"):
            publisher.publish(self.root, self.env)
        self.assertTrue(self.state["release"]["draft"])
        self.assertEqual(self.images[self.latest], "sha256:previous")
