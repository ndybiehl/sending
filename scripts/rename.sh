#!/usr/bin/env bash
# Rename the product everywhere. The single source of truth in code is
# APP_NAME in crates/sending-proto/src/lib.rs; this script also renames the
# crates, binaries, folders, and docs so everything stays consistent.
#
#   scripts/rename.sh newname
set -euo pipefail
new="${1:?usage: scripts/rename.sh <newname>}"
old="$(sed -n 's/^pub const APP_NAME: &str = "\(.*\)";/\1/p' crates/*-proto/src/lib.rs)"
[ -n "$old" ] || { echo "could not find current APP_NAME" >&2; exit 1; }
[ "$old" != "$new" ] || { echo "already named $new"; exit 0; }
old_u="${old//-/_}"; new_u="${new//-/_}"
cap() { printf '%s%s' "$(printf '%s' "${1:0:1}" | tr '[:lower:]' '[:upper:]')" "${1:1}"; }
for d in crates/"$old"*; do git mv "$d" "crates/${new}${d#crates/$old}"; done
git ls-files -z | grep -zv '^LICENSE$' | xargs -0 sed -i.bak \
  -e "s/${old}/${new}/g" -e "s/${old_u}/${new_u}/g" -e "s/$(cap "$old")/$(cap "$new")/g"
find . -name '*.bak' -not -path './target/*' -delete
cargo generate-lockfile >/dev/null 2>&1 || true
echo "Renamed $old -> $new. Review with: git diff --stat"
