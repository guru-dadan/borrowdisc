#!/usr/bin/env bash
# Usage: check-version.sh VERSION < tag-names
#
# Succeeds only if VERSION (x.y.z) is higher than every vx.y.z tag read from
# standard input, one per line. Other lines are ignored.
set -euo pipefail

version="${1:-}"
number='(0|[1-9][0-9]*)'

if [[ ! "$version" =~ ^$number\.$number\.$number$ ]]; then
    echo "Version '$version' is not in the form x.y.z." >&2
    exit 1
fi

latest="$(sed -nE "s/^v($number\.$number\.$number)$/\1/p" | sort -V | tail -n 1)"

if [[ -z "$latest" ]]; then
    echo "First release: $version."
    exit 0
fi

highest="$(printf '%s\n%s\n' "$latest" "$version" | sort -V | tail -n 1)"

if [[ "$version" == "$latest" || "$highest" != "$version" ]]; then
    echo "Rejected: version $version is not higher than the released $latest." >&2
    echo "Raise the version in Cargo.toml first." >&2
    exit 1
fi

echo "Version $version is higher than $latest."
