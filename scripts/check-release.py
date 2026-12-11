"""Allow a release only when its Git tag and all Docker Hub tags are absent."""

import os
from pathlib import Path
import subprocess
import tomllib
import urllib.error
import urllib.request


version = tomllib.loads(Path("crates/operator/Cargo.toml").read_text())["package"]["version"]
tag = subprocess.run(
    ["git", "ls-remote", "--exit-code", "--tags", "origin", f"refs/tags/v{version}"],
    stdout=subprocess.DEVNULL,
)
if tag.returncode not in (0, 2):
    tag.check_returncode()
published = tag.returncode == 0
if not published:
    for repository in ["ipfs-operator", "bootstrap-web", "ipfs-operator-chart"]:
        try:
            with urllib.request.urlopen(
                f"https://hub.docker.com/v2/repositories/wonko/{repository}/tags/{version}/",
                timeout=30,
            ):
                published = True
            break
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise

print(f"Version {version}: {'already published; skipping' if published else 'release allowed'}")
with open(os.environ["GITHUB_OUTPUT"], "a") as output:
    output.write(f"publish={str(not published).lower()}\n")
