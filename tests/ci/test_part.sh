#!/usr/bin/env bash
set -euo pipefail
part=$1
parts=$2
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

cargo test --workspace --locked --tests -- --list --format terse >"$WORK/list"
sed -n 's/: test$//p' "$WORK/list" | LC_ALL=C sort -u >"$WORK/all"
awk -v part="$part" -v parts="$parts" 'NR % parts == part - 1' "$WORK/all" >"$WORK/mine"

names=()
while IFS= read -r name; do
    names+=("$name")
done <"$WORK/mine"
echo "часть $part из $parts: тестов ${#names[@]}, всего $(($(wc -l <"$WORK/all")))"
test "${#names[@]}" -gt 0

if [ "$part" = 1 ]; then
    cargo test --workspace --locked --doc
fi
cargo test --workspace --locked --tests --no-fail-fast -- --exact "${names[@]}" | tee "$WORK/log"

ran=$(awk '/^test result:/ { n += $4 + $6 + $8 } END { print n + 0 }' "$WORK/log")
if [ "$ran" -lt "${#names[@]}" ]; then
    echo "прошло тестов $ran, а должно быть ${#names[@]}"
    exit 1
fi
