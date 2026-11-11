#!/usr/bin/env bash
# Source-shape enforcement only. Compiler acceptance is a separate gate.
set -euo pipefail

paths=()
if (( $# > 0 )); then
  paths=("$@")
else
  while IFS= read -r -d '' path; do
    if [[ "$path" == *.atto ]]; then
      paths+=("$path")
    fi
  done < <(git ls-files -z)
fi

if (( ${#paths[@]} == 0 )); then
  echo "namespace gate: no Atto files found" >&2
  exit 1
fi

failed=0
for path in "${paths[@]}"; do
  if [[ ! -f "$path" ]]; then
    echo "namespace gate: missing file $path" >&2
    failed=1
    continue
  fi
  first=''
  IFS= read -r first < "$path" || true
  if [[ ! "$first" =~ ^use[[:space:]]+namespace[[:space:]]+[A-Za-z_][A-Za-z0-9_]*\;$ ]]; then
    echo "namespace gate: $path must begin with 'use namespace identifier;'" >&2
    failed=1
  fi
  if tail -n +2 "$path" | grep -Eq '^[[:space:]]*(namespace|use[[:space:]]+namespace)[[:space:]]+'; then
    echo "namespace gate: $path has a second/bare namespace declaration" >&2
    failed=1
  fi
done

if (( failed )); then
  exit 1
fi
echo "NAMESPACE_HEADER_SOURCE_GATE=PASS (${#paths[@]} files; NOT a compiler execution result)"
