"""Exercise the local publishing script without building or contacting a registry."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


script = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    templates = root / "charts/ipfs-operator/templates"
    templates.mkdir(parents=True)
    crd = templates / "ipfsnodes.4amlunch.net.yaml"
    log = root / "commands.jsonl"
    stub = root / "nix"
    stub.write_text(
        f"#!{sys.executable}\n"
        "import json, os, sys\n"
        "with open(os.environ['NIX_LOG'], 'a') as log:\n"
        "    log.write(json.dumps(sys.argv[1:]) + '\\n')\n"
        "if sys.argv[2] == '.#crdgen':\n"
        "    print('generated CRD')\n"
        "    sys.exit(int(os.environ.get('FAIL_CRD', '0')))\n"
        "if os.environ.get('FAIL_IMAGE'):\n"
        "    sys.exit(9)\n"
        "with open(os.environ['NIX_LOG'], 'a') as log:\n"
        "    log.write(json.dumps(['published']) + '\\n')\n"
    )
    stub.chmod(0o755)
    env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}", NIX_LOG=str(log))

    def run(arguments, **flags):
        log.write_text("")
        crd.write_text("original CRD\n")
        result = subprocess.run(
            [shutil.which("bash"), str(script), *arguments],
            cwd=root,
            env=dict(env, **flags),
            capture_output=True,
            text=True,
        )
        commands = [json.loads(line) for line in log.read_text().splitlines()]
        assert not list(templates.glob(".crd.*"))
        return result, commands

    for arguments in [[], [""], ["bad/tag"], ["-tag"], ["x" * 129], ["dev", "unknown"], ["dev", "bootstrap-web", "extra"]]:
        result, commands = run(arguments)
        assert result.returncode != 0 and not commands, (arguments, result)
        assert crd.read_text() == "original CRD\n"

    for component in ["ipfs-operator", "bootstrap-web"]:
        result, commands = run(["dev-1", component])
        assert result.returncode == 0, result.stderr
        assert commands[-2:] == [
            ["run", f".#oci-multiarch-{component}.copyToRegistry", "--", f"docker.io/wonko/{component}:dev-1"],
            ["published"],
        ]
        assert crd.read_text() == ("generated CRD\n" if component == "ipfs-operator" else "original CRD\n")

    result, commands = run(["dev"])
    assert result.returncode == 0 and commands[0] == ["run", ".#crdgen"]
    result, commands = run(["dev"], FAIL_CRD="9")
    assert result.returncode != 0 and commands == [["run", ".#crdgen"]]
    assert crd.read_text() == "original CRD\n"
    result, commands = run(["dev"], FAIL_IMAGE="1")
    assert result.returncode != 0 and ["published"] not in commands

print("Local publishing validation, defaults, and failure handling passed")
