"""Validate a completed FlashPad draft and build Tauri v2's stable manifest."""

import argparse
import base64
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import quote, unquote, urlsplit


TAG = re.compile(r"v((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?")


def tag_version(tag):
    match = TAG.fullmatch(tag)
    if not match:
        raise ValueError(f"invalid release tag: {tag}")
    return match[1]


def assert_newer(tag, latest):
    if latest and tuple(map(int, tag_version(tag).split('.'))) <= tuple(map(int, tag_version(latest).split('.'))):
        raise ValueError(f"{tag} is not newer than stable release {latest}")


def expected_assets(version):
    platforms = {
        "darwin-aarch64": "FlashPad_aarch64.app.tar.gz",
        "darwin-x86_64": "FlashPad_x64.app.tar.gz",
        "linux-x86_64-appimage": f"FlashPad_{version}_amd64.AppImage",
        "windows-x86_64-nsis": f"FlashPad_{version}_x64-setup.exe",
        "windows-x86_64-msi": f"FlashPad_{version}_x64_en-US.msi",
    }
    ordinary = {
        f"FlashPad_{version}_aarch64.dmg", f"FlashPad_{version}_x64.dmg",
        f"FlashPad_{version}_amd64.deb", f"FlashPad-{version}-1.x86_64.rpm",
        *platforms.values(),
    }
    return ordinary, platforms


def manifest_for(tag, release, signatures, repository_url, published_at):
    version = tag_version(tag)
    prerelease = tag != f"v{version}"
    if (release.get("tag_name") != tag or release.get("draft") is not True
            or release.get("prerelease") is not prerelease):
        raise ValueError(f"expected an unpublished draft for {tag}")
    ordinary, platforms = expected_assets(version)
    assets = {asset["name"] for asset in release["assets"] if asset["state"] == "uploaded" and asset["size"] > 0}
    required = ordinary if prerelease else ordinary | {f"{name}.sig" for name in platforms.values()}
    if missing := required - assets:
        raise ValueError(f"missing uploaded assets: {', '.join(sorted(missing))}")
    if prerelease:
        return None

    result = {}
    for platform, name in platforms.items():
        signature = (signatures / f"{name}.sig").read_text(encoding="ascii").strip()
        if not base64.b64decode(signature, validate=True):
            raise ValueError(f"empty signature for {name}")
        result[platform] = {
            "signature": signature,
            "url": f"{repository_url}/releases/download/{quote(tag)}/{quote(name)}",
        }
    return {"version": version, "pub_date": published_at, "platforms": result}


def verify_payloads(manifest, bundles, public_key, run=subprocess.run):
    with tempfile.TemporaryDirectory() as directory:
        key = Path(directory) / "updater.pub"
        sig = Path(directory) / "bundle.minisig"
        key.write_bytes(base64.b64decode(public_key.strip(), validate=True))
        for asset in manifest["platforms"].values():
            filename = unquote(urlsplit(asset["url"]).path.rsplit("/", 1)[-1])
            sig.write_bytes(base64.b64decode(asset["signature"], validate=True))
            verified = run(
                ["minisign", "-VQ", "-m", str(bundles / filename), "-p", str(key), "-x", str(sig)],
                check=True, text=True, stdout=subprocess.PIPE,
            )
            versions = [field.removeprefix("version:") for field in verified.stdout.strip().split("\t")
                        if field.startswith("version:")]
            if versions != [manifest["version"]]:
                raise ValueError(f"incorrect signed version for {filename}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--draft", type=Path, required=True)
    parser.add_argument("--signatures", type=Path, required=True)
    parser.add_argument("--repository-url", required=True)
    parser.add_argument("--published-at", required=True)
    parser.add_argument("--latest-stable", default="")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.tag == f"v{tag_version(args.tag)}":
        assert_newer(args.tag, args.latest_stable)
    result = manifest_for(args.tag, json.loads(args.draft.read_text()), args.signatures,
                          args.repository_url, args.published_at)
    if result is not None:
        verify_payloads(result, args.signatures, os.environ["UPDATER_PUBLIC_KEY"])
        args.output.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
