"""Run the Darwin shader FFI tests without an Apple SDK or display."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def main():
    launcher = Path(os.environ["MACOS27"]).resolve(strict=True)
    target = "aarch64-apple-darwin"
    # rustup ignores --target when installing the implicit workspace pin.
    subprocess.run(["rustup", "toolchain", "install", "--profile", "minimal",
                    "--no-self-update"], check=True)
    subprocess.run(["rustup", "target", "add", target], check=True)
    build = subprocess.run(
        ["cargo", "test", "--locked", "-p", "xtty-shader", "--lib", "--target", target,
         "--no-run", "--message-format=json-render-diagnostics"],
        stdout=subprocess.PIPE, text=True, check=True,
    )
    binary, = (item["executable"] for item in map(json.loads, build.stdout.splitlines())
               if item["reason"] == "compiler-artifact" and item["profile"]["test"]
               and item["executable"])
    scratch = Path(".work/tmp")
    scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as directory:
        stage = Path(directory)
        shutil.copy(binary, stage / "shader-test")
        (stage / "tests").mkdir()
        shutil.copy("crates/shader/tests/red.glsl", stage / "tests")
        subprocess.run([launcher, "run", "--", "./shader-test", "--test-threads=1"],
                       cwd=stage, check=True)


if __name__ == "__main__":
    main()
