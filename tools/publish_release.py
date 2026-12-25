"""Resume one Actions release from the immutable files produced by its prepare job."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def output(*args):
    return subprocess.check_output(args)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def image_digest(source):
    result = subprocess.run(["skopeo", "inspect", "--raw", source], capture_output=True)
    if result.returncode == 0:
        return digest(result.stdout)
    message = result.stderr.decode(errors="replace")
    if source.startswith("docker://") and any(
        reason in message.lower() for reason in ("manifest unknown", "name unknown")
    ):
        return None
    raise RuntimeError(message)


def copy_image(source, destination, expected, *, replace=False):
    existing = image_digest(destination)
    if existing == expected:
        return
    if existing is not None and not replace:
        raise RuntimeError(
            f"{destination} already points to {existing}, expected {expected}"
        )
    subprocess.run(
        ["skopeo", "copy", "--preserve-digests", source, destination], check=True
    )
    if image_digest(destination) != expected:
        raise RuntimeError(f"published digest differs for {destination}")


def release_state(repo, tag):
    # Listing with the authenticated release token includes drafts whose pending
    # tag does not exist yet. Failure to read either endpoint aborts the run.
    refs = json.loads(output("gh", "api", f"repos/{repo}/git/matching-refs/tags/{tag}"))
    ref = next(
        (r["object"]["sha"] for r in refs if r["ref"] == f"refs/tags/{tag}"), None
    )
    pages = json.loads(
        output(
            "gh", "api", "--paginate", "--slurp", f"repos/{repo}/releases?per_page=100"
        )
    )
    releases = [
        release for page in pages for release in page if release["tag_name"] == tag
    ]
    if len(releases) > 1:
        raise RuntimeError(f"multiple releases claim {tag}")
    return {"ref": ref, "release": next(iter(releases), None)}


def check_owner(state, commit, marker):
    ref, release = state["ref"], state["release"]
    if ref and (ref != commit or not release):
        raise RuntimeError("the tag already exists outside this release")
    if release and (
        release["target_commitish"] != commit
        or marker not in (release["body"] or "").splitlines()
    ):
        raise RuntimeError(
            "the existing release belongs to different inputs or a different run"
        )


def sync_assets(repo, tag, release, assets, *, verify_only=False):
    endpoint = f"repos/{repo}/releases/{release['id']}/assets?per_page=100"
    remote = {
        asset["name"]: asset for asset in json.loads(output("gh", "api", endpoint))
    }
    if remote.keys() - assets.keys():
        raise RuntimeError(
            f"unexpected release assets: {sorted(remote.keys() - assets.keys())}"
        )
    for name, (path, expected) in assets.items():
        asset = remote.get(name)
        if asset and asset["state"] == "uploaded":
            actual = asset.get("digest") or digest(
                output(
                    "gh",
                    "api",
                    "-H",
                    "Accept: application/octet-stream",
                    f"repos/{repo}/releases/assets/{asset['id']}",
                )
            )
            if actual != expected:
                raise RuntimeError(
                    f"uploaded asset {name} differs from the prepared file"
                )
            continue
        if verify_only or not release["draft"]:
            raise RuntimeError(f"published release is missing a complete {name}")
        if asset:
            if asset["state"] != "starter" or asset["size"] != 0:
                raise RuntimeError(f"unexpected upload state for {name}")
            output(
                "gh",
                "api",
                "--method",
                "DELETE",
                f"repos/{repo}/releases/assets/{asset['id']}",
            )
        output("gh", "release", "upload", tag, str(path), "--repo", repo)
    return all(remote.get(name, {}).get("state") == "uploaded" for name in assets)


def publish(directory, env):
    repo, commit = env["GITHUB_REPOSITORY"], env["COMMIT"]
    image, version, expected = env["IMAGE"], env["VERSION"], env["DIGEST"]
    tag = f"v{version}"
    if (
        output("gh", "api", f"repos/{repo}/git/ref/heads/master", "--jq", ".object.sha")
        .decode()
        .strip()
        != commit
    ):
        raise RuntimeError("release commit differs from live master")
    dist = directory / "dist"
    manifest = dist / "SHA256SUMS"
    checksums = digest(manifest.read_bytes())
    if checksums != "sha256:" + env["CHECKSUMS"]:
        raise RuntimeError("release manifest differs from the prepare job")
    assets = {"SHA256SUMS": (manifest, checksums)}
    for line in manifest.read_text().splitlines():
        sha, name = line.split()
        if Path(name).name != name or name in assets:
            raise RuntimeError(f"invalid name in release manifest: {name}")
        path = dist / name
        if digest(path.read_bytes()) != "sha256:" + sha:
            raise RuntimeError(f"{name} differs from the prepare job")
        assets[name] = (path, "sha256:" + sha)
    source = f"oci-archive:{directory / 'image.tar'}"
    if image_digest(source) != expected:
        raise RuntimeError("OCI image differs from the prepare job")
    marker = f"<!-- atelier-release {env['GITHUB_RUN_ID']} {commit} {expected} {checksums} -->"
    state = release_state(repo, tag)
    check_owner(state, commit, marker)
    copy_image(source, f"docker://{image}:{version}", expected)
    if not state["release"]:
        notes = (
            f"{marker}\n\n"
            f"[Remix a sprite](https://marmikshah.github.io/atelier/remix.html) · "
            f"[What's new](https://github.com/{repo}/blob/{tag}/CHANGELOG.md) · "
            f"[Quick start](https://github.com/{repo}/blob/{tag}/docs/getting-started.md)\n\n"
            f"Install on macOS or Linux\n\n```sh\ncurl -fsSL https://github.com/{repo}/releases/download/{tag}/install.sh | ATELIER_VERSION={tag} sh\n```\n\n"
            f"Install on Windows x64 in PowerShell\n\n```powershell\n$env:ATELIER_VERSION = '{tag}'\nirm https://github.com/{repo}/releases/download/{tag}/install.ps1 | iex\n```\n\n"
            f"Install [Atelier Sprite Preview for VS Code](https://github.com/{repo}/releases/download/{tag}/atelier-preview.vsix) with **Extensions: Install from VSIX…**.\n\n"
            "Try an offline animation in an empty folder\n\n```sh\natelier demo torch --palette blue-fire\n```\n\n"
            f"Commit `{commit}`\n\nImage `{image}:{version}` at `{expected}`\n"
        )
        with tempfile.TemporaryDirectory() as temporary:
            note = Path(temporary) / "release.md"
            note.write_text(notes)
            output(
                "gh",
                "release",
                "create",
                tag,
                "--repo",
                repo,
                "--draft",
                "--target",
                commit,
                "--title",
                tag,
                "--notes-file",
                str(note),
            )
        state = release_state(repo, tag)
        check_owner(state, commit, marker)
    release = state["release"]
    if not release:
        raise RuntimeError("could not find the prepared draft release")
    if not sync_assets(repo, tag, release, assets):
        # Read back the server digests after uploading before making the draft public.
        sync_assets(repo, tag, release, assets, verify_only=True)
    if release["draft"]:
        output("gh", "release", "edit", tag, "--repo", repo, "--draft=false")
    published = release_state(repo, tag)
    check_owner(published, commit, marker)
    if (
        not published["ref"]
        or not published["release"]
        or published["release"]["draft"]
    ):
        raise RuntimeError("GitHub release publication has not completed")
    copy_image(
        f"docker://{image}@{expected}",
        f"docker://{image}:latest",
        expected,
        replace=True,
    )
    print(
        f"Published https://github.com/{repo}/releases/tag/{tag} and {image}@{expected}"
    )


if __name__ == "__main__":
    publish(Path(sys.argv[1]), os.environ)
