"""Validate a Tavluk build before giving a tag run access to signing."""

import base64
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib


def stable(version):
    if not re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}", version):
        raise SystemExit(f"Expected a stable version, got {version!r}")
    return tuple(map(int, version.split(".")))


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def main():
    src = Path("src-tauri")
    package = tomllib.loads((src / "Cargo.toml").read_text())["package"]
    lock = tomllib.loads((src / "Cargo.lock").read_text())["package"]
    version = package["version"]
    below = package["metadata"]["update"]["important_below"]
    if stable(below) > stable(version):
        raise SystemExit("important_below cannot exceed the version being released")
    if [p["version"] for p in lock if p["name"] == "tavluk"] != [version]:
        raise SystemExit("Update Cargo.lock to match Cargo.toml")

    config = json.loads((src / "tauri.conf.json").read_text())
    updater = config["plugins"]["updater"]
    key = updater["pubkey"]
    if not updater.get("requireSignedVersion") or not base64.b64decode(key, validate=True):
        raise SystemExit("Set the updater public key and requireSignedVersion")
    if "version" in config or config["productName"] != "Tavluk":
        raise SystemExit("Use the Cargo version and the Tavluk installer name")

    notes = ""
    build = "true"
    if os.environ["GITHUB_REF_TYPE"] == "tag":
        tag = os.environ["GITHUB_REF_NAME"]
        if tag != "v" + version:
            raise SystemExit(f"Expected tag v{version}")
        git("merge-base", "--is-ancestor", "HEAD", "refs/remotes/origin/main")
        repo = os.environ["GITHUB_REPOSITORY"]
        endpoint = f"https://github.com/{repo}/releases/latest/download/latest.json"
        if os.environ["PRIVATE"] != "false" or updater["endpoints"] != [endpoint]:
            raise SystemExit("The update URL must point to this public GitHub repository")
        # Only an annotated tag carries a message intended for the user.
        ref = "refs/tags/" + tag
        if git("cat-file", "-t", ref) == "tag":
            notes = git("for-each-ref", "--format=%(contents:subject)", ref)
            notes = " ".join(notes.split())[:500]
    elif os.environ["GITHUB_EVENT_NAME"] == "push" and "v" + version in git("tag", "--points-at", "HEAD").split():
        # The run of the tag, pushed together with main, builds this commit.
        build = "false"
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"version={version}\nbuild={build}\nbelow={below}\nkey={key}\nnotes={notes}", file=output)


if __name__ == "__main__":
    main()
