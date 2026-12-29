#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 The rocotodb authors

# Checks that every tracked file starts with the license header that
# CLAUDE.md asks for ("Every file"). The header is two lines, in the
# file's own comment syntax:
#
#   // SPDX-License-Identifier: MIT OR Apache-2.0
#   // Copyright (c) 2026 The rocotodb authors
#
# Both lines must appear within the first five lines, which leaves room
# for a `#!` line or the `<!--` that opens a Markdown comment. Files that
# can't hold a comment are skipped.
#
# Usage: scripts/check-headers.sh   (from anywhere in the repository)
# Exits 1, listing the files, if any file is missing its header.

set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

spdx='SPDX-License-Identifier: MIT OR Apache-2.0'
copyright='Copyright \(c\) 20[0-9]{2} The rocotodb authors'

missing=()
while IFS= read -r -d '' file; do
  case "$file" in
    # Formats with no comment syntax, and the license texts themselves.
    *.json | Cargo.lock | LICENSE-*) continue ;;
  esac
  head=$(head -n 5 -- "$file")
  if ! grep -qF -- "$spdx" <<<"$head" || ! grep -qE -- "$copyright" <<<"$head"; then
    missing+=("$file")
  fi
done < <(git ls-files -z)

if ((${#missing[@]})); then
  echo "These files are missing the license header (see CLAUDE.md, \"Every file\"):"
  printf '  %s\n' "${missing[@]}"
  exit 1
fi
echo "Every file has its license header."
