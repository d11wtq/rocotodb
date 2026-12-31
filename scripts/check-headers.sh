#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 The rocotodb authors

# Checks that every tracked file starts with the license header that
# CLAUDE.md asks for ("Every file"): two comment lines, before anything
# else. Only a `#!` line may come first. The header takes one of two
# forms, depending on the file's comment syntax:
#
#   // SPDX-License-Identifier: MIT OR Apache-2.0     Rust: `//`
#   // Copyright (c) 2026 The rocotodb authors        TOML, YAML, shell: `#`
#
#   <!--                                              Markdown
#   SPDX-License-Identifier: MIT OR Apache-2.0
#   Copyright (c) 2026 The rocotodb authors
#   -->
#
# Both lines must use the same comment marker, so a file can't pass by
# mentioning the license somewhere else, such as in a string. Files that
# can't hold a comment are skipped.
#
# Usage: scripts/check-headers.sh   (from anywhere in the repository)
# Exits 1, listing the files, if any file is missing its header.

set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

spdx='SPDX-License-Identifier: MIT OR Apache-2.0'
copyright='Copyright \(c\) 20[0-9]{2} The rocotodb authors'

# Whether the file named $1 starts with a valid header.
has_header() {
  # The first five lines. A loop rather than `mapfile`, which macOS's
  # bash 3.2 lacks; `|| [[ -n $line ]]` keeps a last line with no newline.
  local lines=() line
  while ((${#lines[@]} < 5)) && { IFS= read -r line || [[ -n $line ]]; }; do
    lines+=("$line")
  done <"$1"
  # A `#!` line may come first, as the kernel needs it there.
  if [[ ${lines[0]-} == '#!'* ]]; then
    lines=("${lines[@]:1}")
  fi
  local first=${lines[0]-} second=${lines[1]-}
  if [[ $first == '<!--' ]]; then
    [[ ${lines[1]-} == "$spdx" ]] &&
      [[ ${lines[2]-} =~ ^${copyright}$ ]] &&
      [[ ${lines[3]-} == '-->' ]]
    return
  fi
  local marker
  for marker in '//' '#'; do
    if [[ $first == "$marker $spdx" ]]; then
      [[ $second =~ ^${marker}\ ${copyright}$ ]]
      return
    fi
  done
  return 1
}

# The file list goes through a file, not straight into the loop, so that
# `set -e` sees git fail. A process substitution would hide its exit
# status, and an empty list would then "pass".
list=$(mktemp)
trap 'rm -f "$list"' EXIT
git ls-files -z >"$list"

missing=()
while IFS= read -r -d '' file; do
  case "$file" in
    # Formats with no comment syntax, and the license texts themselves.
    # proptest writes its regression files itself.
    *.json | *.proptest-regressions | Cargo.lock | */Cargo.lock | LICENSE-*) continue ;;
  esac
  has_header "$file" || missing+=("$file")
done <"$list"

if ((${#missing[@]})); then
  echo "These files are missing the license header (see CLAUDE.md, \"Every file\"):"
  printf '  %s\n' "${missing[@]}"
  exit 1
fi
echo "Every file has its license header."
