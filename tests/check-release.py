"""Check release decisions without contacting GitHub or Docker Hub."""

from contextlib import nullcontext
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from unittest.mock import patch
import urllib.error


script = Path(sys.argv[1]).resolve()
missing = urllib.error.HTTPError("fixture", 404, "Not Found", None, None)
cases = [
    (0, [], False, None),
    (2, [missing] * 3, True, None),
    (128, [], None, subprocess.CalledProcessError),
]
for index in range(3):
    cases.append((2, [missing] * index + [nullcontext()], False, None))
for status in [401, 403, 429, 500]:
    error = urllib.error.HTTPError("fixture", status, "Lookup failed", None, None)
    cases.append((2, [error], None, urllib.error.HTTPError))
cases.append((2, [urllib.error.URLError("offline")], None, urllib.error.URLError))

with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    manifest = root / "crates/operator/Cargo.toml"
    manifest.parent.mkdir(parents=True)
    manifest.write_text('[package]\nversion = "0.5.3"\n')
    output = root / "output"
    previous_directory = Path.cwd()
    try:
        os.chdir(root)
        for returncode, responses, publish, error_type in cases:
            output.write_text("")
            with (
                patch.dict(os.environ, GITHUB_OUTPUT=str(output)),
                patch("subprocess.run", return_value=subprocess.CompletedProcess([], returncode)) as git,
                patch("urllib.request.urlopen", side_effect=responses) as lookup,
            ):
                try:
                    runpy.run_path(str(script), run_name="__main__")
                except Exception as error:
                    assert error_type is not None and isinstance(error, error_type), error
                else:
                    assert error_type is None, "Failed lookups must block the release"
                expected = "" if publish is None else f"publish={str(publish).lower()}\n"
                assert output.read_text() == expected
                assert git.call_args.args[0][-1] == "refs/tags/v0.5.3"
                if returncode != 2:
                    lookup.assert_not_called()
                for call in lookup.call_args_list:
                    assert call.args[0].endswith("/tags/0.5.3/")
    finally:
        os.chdir(previous_directory)

print("Release guards for existing tags, new versions, partial releases, and lookup errors passed")
