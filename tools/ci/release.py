"""Validate a Tavluk build before giving a tag run access to signing."""

import base64
import json
import os
from pathlib import Path
import re
import subprocess
import tomllib


MESSAGES = json.loads((Path(__file__).resolve().parents[1] / "i18n" / "release.en.json").read_text(encoding="utf-8"))


def stable(version):
    if not re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}", version):
        raise SystemExit(MESSAGES["unstableVersion"].format(version=version))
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
        raise SystemExit(MESSAGES["thresholdExceedsRelease"])
    if [p["version"] for p in lock if p["name"] == "tavluk"] != [version]:
        raise SystemExit(MESSAGES["outdatedLockfile"])

    config = json.loads((src / "tauri.conf.json").read_text())
    updater = config["plugins"]["updater"]
    key = updater["pubkey"]
    if not updater.get("requireSignedVersion") or not base64.b64decode(key, validate=True):
        raise SystemExit(MESSAGES["updaterSettingsRequired"])
    if "version" in config or config["productName"] != "Tavluk":
        raise SystemExit(MESSAGES["useCargoVersion"])

    notes = ""
    build = "true"
    if os.environ["GITHUB_REF_TYPE"] == "tag":
        tag = os.environ["GITHUB_REF_NAME"]
        if tag != "v" + version:
            raise SystemExit(MESSAGES["unexpectedTag"].format(version=version))
        git("merge-base", "--is-ancestor", "HEAD", "refs/remotes/origin/main")
        repo = os.environ["GITHUB_REPOSITORY"]
        endpoint = f"https://github.com/{repo}/releases/latest/download/latest.json"
        if os.environ["PRIVATE"] != "false" or updater["endpoints"] != [endpoint]:
            raise SystemExit(MESSAGES["usePublicRepository"])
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
        # Later jobs have no checkout. Pass rendered data through the environment.
        labels = {
            "required": MESSAGES["updaterKeyRequired"],
            "exists": MESSAGES["releaseExists"].format(tag=f"v{version}"),
            "downloads": MESSAGES["releaseDownloads"].format(setup=f"tavluk-{version}-windows-x64.exe"),
        }
        print("labels=" + json.dumps(labels), file=output)


if __name__ == "__main__":
    main()
