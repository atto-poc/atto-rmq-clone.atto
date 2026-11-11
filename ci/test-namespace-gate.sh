#!/usr/bin/env bash
set -euo pipefail

gate="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/check-namespace.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

cat > "$tmp/good.atto" <<'ATTO'
use namespace protocol;

// A comment may follow, but never precede the namespace selector.
define module Smoke
end
ATTO

cat > "$tmp/comment-first.atto" <<'ATTO'
// Header must not be hidden behind a comment.
use namespace protocol;
define module Smoke
end
ATTO

cat > "$tmp/bare.atto" <<'ATTO'
namespace protocol;
define module Smoke
end
ATTO

cat > "$tmp/duplicate.atto" <<'ATTO'
use namespace protocol;
use namespace alternate;
define module Smoke
end
ATTO

cat > "$tmp/empty.atto" <<'ATTO'
ATTO

bash "$gate" "$tmp/good.atto" >/dev/null
for bad in comment-first bare duplicate empty; do
  if bash "$gate" "$tmp/$bad.atto" >/dev/null 2>&1; then
    echo "negative namespace mutation admitted: $bad" >&2
    exit 1
  fi
done
echo "NAMESPACE_HEADER_NEGATIVE_MUTATIONS=PASS (4/4)"
