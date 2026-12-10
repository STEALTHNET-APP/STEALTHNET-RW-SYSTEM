#!/usr/bin/env bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
failed=0

mkdir -p "$WORK/bin"
cat >"$WORK/bin/cargo" <<'EOF'
#!/bin/sh
set -eu
s=$FAKE_CARGO
case " $* " in
    *" --list "*) cat "$s/list"; exit "$(cat "$s/list.code")" ;;
    *" --doc "*) echo doc >>"$s/doc"; exit 0 ;;
esac
while [ "$1" != --exact ]; do shift; done
shift
for name in "$@"; do echo "$name" >>"$s/ran"; done
code=$(cat "$s/run.code")
lost=$(cat "$s/lost")
echo "test result: ok. $(($# - lost)) passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s"
echo "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s"
exit "$code"
EOF
chmod +x "$WORK/bin/cargo"

reset() {
    rm -rf "$WORK/state"
    mkdir "$WORK/state"
    : >"$WORK/state/ran"
    : >"$WORK/state/doc"
    echo 0 >"$WORK/state/list.code"
    echo 0 >"$WORK/state/run.code"
    echo 0 >"$WORK/state/lost"
    : >"$WORK/state/list"
    local i
    for i in $(seq 1 "$1"); do
        echo "модуль_$((i % 3))::tests::тест_номер_$i: test" >>"$WORK/state/list"
    done
}

part() {
    PATH="$WORK/bin:$PATH" FAKE_CARGO="$WORK/state" bash "$ROOT/tests/ci/test_part.sh" "$1" "$2" >"$WORK/out" 2>&1
}

every() {
    local i
    for i in $(seq 1 "$1"); do
        part "$i" "$1" || { cat "$WORK/out"; exit 1; }
    done
}

check() {
    if [ "$1" = "$2" ]; then
        echo "ok: $3"
    else
        echo "НЕ ТАК: $3 (получилось $1, нужно $2)"
        cat "$WORK/out"
        failed=1
    fi
}

for parts in 1 3 4; do
    reset 25
    every "$parts"
    sed 's/: test$//' "$WORK/state/list" | sort >"$WORK/want"
    sort "$WORK/state/ran" >"$WORK/got"
    if cmp -s "$WORK/want" "$WORK/got"; then same=да; else same=нет; fi
    check "$same" да "частей $parts: каждый тест прошёл ровно один раз"
    check "$(($(wc -l <"$WORK/state/doc")))" 1 "частей $parts: примеры из документации проверены один раз"
done

reset 25
echo "второй_пакет::tests::тест_номер_1: test" >>"$WORK/state/list"
head -n 1 "$WORK/state/list" >>"$WORK/state/list"
every 4
check "$(sort "$WORK/state/ran" | uniq -d | wc -l | tr -d ' ')" 0 "одинаковое имя в двух пакетах запускается в одной части"

fails() {
    if part 1 4; then code=0; else code=1; fi
    check "$code" 1 "$1"
}

reset 0
fails "пустой список тестов — ошибка"
reset 25
echo 101 >"$WORK/state/list.code"
fails "не собралось — ошибка"
reset 25
echo 101 >"$WORK/state/run.code"
fails "тест упал — ошибка"
reset 25
echo 1 >"$WORK/state/lost"
fails "прошло меньше тестов, чем нужно, — ошибка"

exit "$failed"
