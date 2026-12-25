"""Verify the CI and release VSIX against the checked-out extension."""

import json
from pathlib import Path
import sys
from xml.etree import ElementTree
from zipfile import ZipFile


def verify(path):
    root = Path(__file__).resolve().parents[1] / "integrations" / "vscode"
    package = json.loads((root / "package.json").read_bytes())
    with ZipFile(path) as archive:
        manifest = ElementTree.fromstring(archive.read("extension.vsixmanifest"))
        identity = manifest.find(".//{*}Identity")
        if (
            identity is None
            or identity.get("Publisher") != package["publisher"]
            or identity.get("Id") != package["name"]
            or identity.get("Version") != package["version"]
        ):
            raise ValueError("VSIX identity differs from the extension manifest")

        # Check all runtime modules, including new ones omitted from package.files.
        files = {
            "extension/" + file.relative_to(root).as_posix(): file
            for pattern in (
                "*.js",
                "*.html",
                "*.css",
                "*.json",
                "syntaxes/*.json",
                package["icon"],
            )
            for file in root.glob(pattern)
            if file.name != "package-lock.json"
        }
        files["extension/LICENSE.txt"] = root / "LICENSE"
        # vsce rewrites the README links and generates the package metadata.
        expected = [
            *files,
            "extension/readme.md",
            "extension.vsixmanifest",
            "[Content_Types].xml",
        ]
        if sorted(archive.namelist()) != sorted(expected):
            raise ValueError("Unexpected or missing files in the VSIX")
        for name, source in files.items():
            if archive.read(name) != source.read_bytes():
                raise ValueError(f"Packaged {name} differs from the checkout")
        if corrupt := archive.testzip():
            raise ValueError(f"Corrupt file in the VSIX: {corrupt}")


if __name__ == "__main__":
    verify(sys.argv[1])
