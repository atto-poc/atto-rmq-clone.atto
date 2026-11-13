#!/usr/bin/env python3
"""Reconstruct original Git SHA1 commit+tree with an explicitly sparse worktree.

The manifest is sourced from the original GitHub Git Trees endpoint. Every
tree object is hashed from original (path, mode, type, sha) entries. Only
physically mirrored blobs are admitted to the worktree. No source-org token
or fetch is used by the destination runner.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

SPECS = {
    "java": dict(
        head="e6098659c2e1641564bb5835b4dbb92a6a00b1a8",
        tree="a7a26692f672967c36aa8e9c10ca79367597ed71",
        parent="233605d72a1698733a84fb7a0789f8048dc168a1",
        author="oresoftware",
        email="alexander.d.mills@gmail.com",
        stamp=1794354644,
        zone="-0500",
        message="test(state): retain schema authority and unsupported-isolation admission fences\n",
        count=1950,
    ),
    "router": dict(
        head="4c28fe37178f52ebe4bd504d608ff42215f1ec48",
        tree="e87874093864a68ff7bf4e5aa8f3867d589e8cba",
        parents=["71d2f5dfdbf50e4fc7e5439921864cf5f05b17f2"],
        author="Mr. Denman Mills",
        email="alexmillsmail@gmail.com",
        stamp=1794410595,
        zone="-0600",
        message="docs(router): align security integration status with executed exact-source evidence\n\nReplace stale NOT_EXECUTED status with source-scoped Java guest/HTTP proof and direct reviewers to per-head receipts. Keep generation-identity authority and independent review explicitly open; no code or fixture changes.",
        count=43,
    ),
    "spin": dict(
        head="6b41ab41fd31fe1efb5443314985c2eb52a1b107",
        tree="8e9fc69f1ad5a6b4677362f54c2db4f2f3cf0743",
        parents=["81b5785805a0fd3b4d7e4fe03d81fa36bef67a30"],
        author="Mr. Denman Mills",
        email="alexmillsmail@gmail.com",
        stamp=1794410635,
        zone="-0600",
        message="docs(spin): correct stale router pin and exact-source execution claims\n\nMake the Gitlink authoritative instead of obsolete text SHA, document executed Java-backed original-script/HTTP evidence and its sparse/evidence bounds, retain issue #52 as open, and point the submodule to current Router #51 documentation checkpoint.",
        count=260,
    ),

}


def git(path: Path, *args: str, payload: bytes | None = None) -> str:
    result = subprocess.run(
        ["git", "-C", str(path), *args],
        input=payload,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if result.returncode:
        raise RuntimeError(
            f"git {' '.join(args)} failed {result.returncode}: "
            f"{result.stderr.decode('utf-8', 'replace')[:900]}"
        )
    return result.stdout.decode("utf-8").strip()


def entries_from_manifest(manifest: Path, expected_count: int):
    entries = []
    seen = set()
    for index, line in enumerate(manifest.read_text(encoding="utf-8").splitlines(), 1):
        parts = line.split("\t")
        if len(parts) != 4:
            raise RuntimeError(f"invalid manifest fields at {index}")
        path, mode, type_, sha = parts
        components = path.split("/")
        if (
            not path or path.startswith("/") or "\\" in path
            or any(p in ("", ".", "..") for p in components)
            or any(ord(c) < 32 for c in path)
            or path in seen
            or not re.fullmatch(r"[0-9a-f]{40}", sha)
        ):
            raise RuntimeError(f"invalid path, duplicate, or SHA at {index}: {path!r}")
        if (mode, type_) not in (
            ("100644", "blob"), ("100755", "blob"), ("160000", "commit")
        ):
            raise RuntimeError(f"unexpected file mode {mode} / {type_}")
        seen.add(path)
        entries.append((path, mode, type_, sha))
    if len(entries) != expected_count:
        raise RuntimeError(f"wrong manifest count: {len(entries)} != {expected_count}")
    return entries


def reconstruct_trees(repo: Path, entries, expected_root: str):
    folders = defaultdict(list)
    for path, mode, typ, sha in entries:
        parts = path.split("/")
        for depth in range(1, len(parts)):
            folders.setdefault("/".join(parts[:depth]), [])
        parent = "/".join(parts[:-1])
        folders[parent].append((parts[-1], mode, typ, sha))
    folders.setdefault("", [])
    computed = {}
    for folder in sorted(
        folders, key=lambda value: 0 if not value else value.count("/") + 1,
        reverse=True
    ):
        children = list(folders[folder])
        children += [
            (child.rsplit("/", 1)[-1], "040000", "tree", child_sha)
            for child, child_sha in computed.items()
            if child and child.rsplit("/", 1)[0] == folder
            or child and "/" not in child and folder == ""
        ]
        # Git mktree sorts entries using Git's canonical tree ordering.
        manifest = "".join(
            f"{mode} {typ} {sha}\t{name}\n"
            for name, mode, typ, sha in children
        ).encode("utf-8")
        computed[folder] = git(repo, "mktree", "--missing", payload=manifest)
    root = computed[""]
    if root != expected_root:
        raise RuntimeError(f"source root Git tree mismatch {root} != {expected_root}")
    return root, len(computed)


def commit_bytes(spec: dict) -> bytes:
    author = f"{spec['author']} <{spec['email']}> {spec['stamp']} {spec['zone']}"
    parent_lines = "".join(f"parent {p}\n" for p in (spec["parents"] if "parents" in spec else [spec["parent"]]))
    body = (
        f"tree {spec['tree']}\n"
        f"{parent_lines}"
        f"author {author}\n"
        f"committer {author}\n"
        f"\n"
        f"{spec['message']}"
    )
    return body.encode("utf-8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--kind", required=True, choices=SPECS)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--input", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    spec = SPECS[args.kind]
    source = args.input.resolve(strict=True)
    out = args.output.resolve()
    if out.exists() and any(out.iterdir()):
        raise RuntimeError(f"output must be empty: {out}")
    out.mkdir(parents=True, exist_ok=True)
    git(out, "init", "-q", "-b", "main")
    entries = entries_from_manifest(args.manifest, spec["count"])
    sha_map = {path: (mode, typ, sha) for path, mode, typ, sha in entries}
    tree, tree_count = reconstruct_trees(out, entries, spec["tree"])

    materialized = []
    for file in source.rglob("*"):
        if not file.is_file():
            continue
        relative = file.relative_to(source).as_posix()
        if args.kind == "spin" and relative.startswith("dependencies/http-routing/"):
            continue  # independent router checkout is created separately.
        if relative not in sha_map:
            raise RuntimeError(f"untracked source mirror file: {relative}")
        mode, typ, expected = sha_map[relative]
        if typ != "blob":
            raise RuntimeError(f"cannot materialize non-blob: {relative}")
        actual = git(out, "hash-object", "-w", str(file))
        if actual != expected:
            raise RuntimeError(f"wrong physical blob {relative}: {actual} != {expected}")
        materialized.append(relative)

    if args.kind == "java" and len(materialized) != 286:
        raise RuntimeError(f"expected 286 Java build inputs; got {len(materialized)}")
    if args.kind == "router" and len(materialized) != 43:
        raise RuntimeError(f"expected 43 complete router blobs; got {len(materialized)}")
    if args.kind == "spin" and len(materialized) < 14:
        raise RuntimeError(f"insufficient real Spin input files: {len(materialized)}")

    raw = commit_bytes(spec)
    direct = hashlib.sha1(
        b"commit " + str(len(raw)).encode("ascii") + b"\x00" + raw
    ).hexdigest()
    if direct != spec["head"]:
        raise RuntimeError(f"original commit identity mismatch {direct}")
    commit = git(out, "hash-object", "-t", "commit", "-w", "--stdin", payload=raw)
    if commit != spec["head"]:
        raise RuntimeError("Git commit object identity differs from original")
    git(out, "update-ref", "refs/heads/main", commit)
    git(out, "symbolic-ref", "HEAD", "refs/heads/main")

    git(out, "config", "core.sparseCheckout", "true")
    git(out, "config", "core.sparseCheckoutCone", "false")
    sparse = sorted({"/" + p for p in materialized})
    if args.kind == "spin":
        sparse.append("/dependencies/http-routing")
    (out / ".git" / "info" / "sparse-checkout").write_text(
        "\n".join(sparse) + "\n", encoding="utf-8"
    )
    (out / ".git" / "info" / "exclude").write_text(
        "# Build artifacts are not part of original source\n/target/\n",
        encoding="utf-8",
    )
    git(out, "reset", "--hard", "HEAD")
    if git(out, "rev-parse", "HEAD") != spec["head"]:
        raise RuntimeError("HEAD mismatch")
    if git(out, "rev-parse", "HEAD^{tree}") != spec["tree"]:
        raise RuntimeError("HEAD tree mismatch")
    status = git(out, "status", "--porcelain", "--untracked-files=all")
    if status:
        raise RuntimeError(f"sparse checkout not clean: {status[:300]}")
    print(json.dumps({
        "kind": args.kind,
        "original_head": commit,
        "original_root_tree": tree,
        "tree_objects_rebuilt": tree_count,
        "source_manifest_entries": len(entries),
        "physically_materialized_blobs": len(materialized),
        "intentionally_missing_other_blob_contents": (
            len([x for x in entries if x[2] == "blob"]) - len(materialized)
        ),
        "checkout_status": "CLEAN",
    }, sort_keys=True))


if __name__ == "__main__":
    main()
