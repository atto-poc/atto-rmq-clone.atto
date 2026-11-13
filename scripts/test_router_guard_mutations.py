#!/usr/bin/env python3
"""Detect removal of Router guards using compiling/running Atto guest fixtures.

Only a *successful* mutated frontend check and guest execution with different
golden stdout counts as an effective negative control. Compiler/runner errors
are not treated as evidence. All mutations run in throwaway copies.
"""
from __future__ import annotations

import argparse
import difflib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

CASES = (
    (
        "reject_empty_named_segment",
        'if parameter_child >= 0 && current_segment != ""; then',
        'if parameter_child >= 0; then',
    ),
    (
        "replay_local_route_winner",
        'if winner != decision.endpoint_index; then',
        'if false; then',
    ),
)


def invoke(cmd: list[str], cwd: Path, env: dict[str, str]) -> str:
    result = subprocess.run(
        cmd, cwd=cwd, env=env, text=True, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, timeout=90, check=False,
    )
    if result.returncode:
        raise RuntimeError(
            f"mutated frontend/guest did not execute successfully "
            f"(exit {result.returncode}); not valid negative evidence:\n"
            f"{result.stderr[-1600:]}"
        )
    return result.stdout


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--router", type=Path, required=True)
    parser.add_argument("--compiler", type=Path, required=True)
    args = parser.parse_args()
    router = args.router.resolve(strict=True)
    compiler = args.compiler.resolve(strict=True)
    if not (compiler / "target/classpath.txt").is_file():
        raise RuntimeError("pinned Java compiler classpath was not built")
    golden = (router / "tests/expected.txt").read_text(encoding="utf-8")
    original = (router / "src/http_routing.atto").read_text(encoding="utf-8")
    for label, needle, replacement in CASES:
        if original.count(needle) != 1:
            raise RuntimeError(f"mutation anchor missing or ambiguous: {label}")
        with tempfile.TemporaryDirectory(prefix=f"atto-{label}-") as tmp:
            replica = Path(tmp) / "router"
            shutil.copytree(router, replica, ignore=shutil.ignore_patterns(".git"))
            source = replica / "src/http_routing.atto"
            source.write_text(
                original.replace(needle, replacement, 1), encoding="utf-8"
            )
            env = dict(os.environ)
            env["ORESLANG_SOURCE_DIR"] = str(compiler)
            tool = str(replica / "scripts/compiler.sh")
            fixture = str(replica / "tests/router_semantics.atto")
            invoke([tool, "--check", "--platform=server", fixture], replica, env)
            actual = invoke([tool, "--platform=server", fixture], replica, env)
            if actual == golden:
                raise RuntimeError(
                    f"mutation undetected by guest assertion suite: {label}"
                )
            diff = list(difflib.unified_diff(
                golden.splitlines(), actual.splitlines(),
                fromfile="expected", tofile=f"mutant-{label}", lineterm=""
            ))
            print(f"MUTATION_DETECTED {label}: successful guest run differed from golden")
            for line in diff[:15]:
                print(line)
    print(f"ROUTER_GUEST_NEGATIVE_MUTATIONS_PASS {len(CASES)}/{len(CASES)}")


if __name__ == "__main__":
    main()
