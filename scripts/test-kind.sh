#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 The rocotodb authors

# Runs one kind of test for one crate, as CI's per-crate jobs do:
#
#   scripts/test-kind.sh unit rocoto-ir           the #[cfg(test)] modules
#   scripts/test-kind.sh integration rocoto-ir    the files in tests/
#   scripts/test-kind.sh doc rocoto-ir            examples in doc comments
#
# Cargo refuses `--lib`, `--test '*'` or `--doc` for a crate with no such
# target, such as `--doc` for a crate that is only a binary. So this
# looks the crate's targets up first, and when there is nothing of that
# kind, it says so and passes, rather than failing the job.

set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

kind=${1:?usage: $0 unit|integration|doc <crate>}
crate=${2:?usage: $0 unit|integration|doc <crate>}

# The kinds of each of the crate's targets: lib, bin, test, bench, ...
targets=$(cargo metadata --no-deps --format-version 1 --locked \
  | jq -r --arg crate "$crate" \
    '.packages[] | select(.name == $crate) | .targets[] | .kind[]')
if [[ -z $targets ]]; then
  echo "No crate named $crate in this workspace." >&2
  exit 1
fi
has() { grep -qx "$1" <<<"$targets"; }
# A procedural macro crate is a library too, but cargo calls its target
# `proc-macro`; `--lib` and `--doc` both accept it.
has_lib() { has lib || has proc-macro; }

args=()
case "$kind" in
  unit)
    if has_lib; then args+=(--lib); fi
    if has bin; then args+=(--bins); fi
    ;;
  integration)
    if has test; then args+=(--test '*'); fi
    ;;
  doc)
    if has_lib; then args+=(--doc); fi
    ;;
  *)
    echo "Unknown kind of test: $kind (expected unit, integration or doc)." >&2
    exit 1
    ;;
esac

if ((${#args[@]} == 0)); then
  # GitHub shows `::notice::` lines on the run's summary page.
  echo "::notice::$crate has no $kind tests."
  exit 0
fi
cargo test -p "$crate" --locked "${args[@]}"
