#!/usr/bin/env python3
"""Fail-closed proof of the exact source Git blob subset in a private CI carrier.

This reports a partial mirror as partial. It does not claim the 2,243-file
source repository is complete or that Maven's compiler build covers tests.
No network, Github tokens, or cross-organization checkout are needed.
"""
from __future__ import annotations

import json
from pathlib import Path
import re
import subprocess
import sys

SOURCE_HEAD = "1adff9202b40021ccd5fc8ebdb07321543612709"
SOURCE_ROOT = "4d05c1c50d7ae274598d4c092279b05c00388a6e"
SOURCE_MAIN = "82b6cdb36f3e27b5418cba0159fe3fecdfdae801"
SOURCE_BLOBS = 2243
HEX = re.compile(r"[0-9a-f]{40}\\Z")


def fail(message: str) -> None:
    raise ValueError(message)


def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            fail("duplicate manifest key: " + key)
        result[key] = value
    return result


def git(*args) -> bytes:
    return subprocess.run(
        ["git", *args], check=True, capture_output=True
    ).stdout


def check() -> None:
    path = Path("ci/java-pr3105-source-manifest.json")
    data = path.read_bytes()
    if len(data) > 500_000:
        fail("manifest over byte limit")
    m = json.loads(data, object_pairs_hook=unique_pairs)
    if type(m) is not dict or m.get("schema") != "atto-java-exact-root-mirror-v1":
        fail("bad manifest schema")
    if m.get("source_commit") != SOURCE_HEAD or m.get("source_root_tree") != SOURCE_ROOT:
        fail("wrong source provenance")
    if m.get("source_repo") != "ores-truffle-oreslang/oreslang-source.java":
        fail("wrong source repository")
    if m.get("mirror_repo") != "atto-poc/atto-rmq-clone.atto":
        fail("wrong mirror repository")
    if m.get("source_blob_count") != SOURCE_BLOBS:
        fail("incorrect source file count")
    index = m.get("source_files")
    if type(index) is not list or len(index) != SOURCE_BLOBS:
        fail("incomplete source index")
    expected = {}
    for entry in index:
        if type(entry) is not dict or set(entry) != {"path", "mode", "sha"}:
            fail("malformed original Git tree entry")
        p, mode, sha = entry["path"], entry["mode"], entry["sha"]
        if (type(p) is not str or not p or p.startswith("/")
                or "\\" in p or any(c in ("", ".", "..", ".git")
                                      for c in p.split("/")) or p in expected
                or mode not in ("100644", "100755")
                or type(sha) is not str or HEX.fullmatch(sha) is None):
            fail("invalid or duplicate original entry")
        expected[p] = (mode, sha)
    if git("rev-parse", "HEAD:java-full-source/src/main/java").decode().strip() != SOURCE_MAIN:
        fail("entire production Java Git subtree is not exact")

    output = git("ls-tree", "-r", "-z", "HEAD:java-full-source")
    seen = set()
    matched = 0
    for item in output.split(b"\\0"):
        if not item:
            continue
        meta, raw_name = item.split(b"\\t", 1)
        mode, kind, sha = meta.decode("ascii").split(" ")
        name = raw_name.decode("utf-8")
        if name in seen:
            fail("duplicate carrier Git path: " + name)
        seen.add(name)
        if kind != "blob" or expected.get(name) != (mode, sha):
            fail("carrier contains unverified source blob: " + name)
        matched += 1
    missing = SOURCE_BLOBS - matched
    if missing < 0:
        fail("carrier contains too many Git blobs")
    if type(m.get("matched_blob_count")) is not int or m["matched_blob_count"] != matched:
        fail("stale matched count")
    if type(m.get("missing_blob_count")) is not int or m["missing_blob_count"] != missing:
        fail("stale missing count")
    root = git("rev-parse", "HEAD:java-full-source").decode().strip()
    if missing:
        if m.get("source_tree_status") != "INCOMPLETE_DO_NOT_CLAIM_FULL_REPO_MIRROR":
            fail("partial mirror incorrectly classified as complete")
        if root == SOURCE_ROOT:
            fail("root equality contradicts missing blobs")
    else:
        if root != SOURCE_ROOT or m.get("source_tree_status") != "EXACT_FULL_TREE":
            fail("complete mirror requires exact source root SHA")
    print(f"SOURCE_BLOB_IDENTITY_PASS={matched}/{SOURCE_BLOBS}")
    print(f"SOURCE_BLOBS_MISSING={missing}")
    print(f"FULL_SOURCE_TREE_SHA_MATCH={'PASS' if missing == 0 else 'NOT_ESTABLISHED'}")


if __name__ == "__main__":
    try:
        check()
    except (ValueError, OSError, subprocess.CalledProcessError, UnicodeError,
            KeyError, TypeError) as exc:
        print("SOURCE_MIRROR_REJECTED:", exc, file=sys.stderr)
        raise SystemExit(1)
