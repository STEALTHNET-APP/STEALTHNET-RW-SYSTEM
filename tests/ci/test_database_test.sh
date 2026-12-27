#!/usr/bin/env bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
failed=0
OWN=ghcr.io/stealthnet-app/stealthnet-rw-system:test-postgres-16
GOOGLE=mirror.gcr.io/library/postgres:16-alpine
AMAZON=public.ecr.aws/docker/library/postgres:16-alpine

mkdir "$WORK/bin"
cat >"$WORK/bin/docker" <<'EOF'
#!/bin/sh
set -eu
s=$FAKE_DOCKER
echo "$*" >>"$s/calls"
less() { left=$(cat "$s/$1"); [ "$left" -gt 0 ] || return 1; echo "$((left - 1))" >"$s/$1"; }
case "$1" in
    pull)
        for last; do :; done
        if less limited; then echo "toomanyrequests: Data limit exceeded" >&2; exit 1; fi
        grep -qx "$last" "$s/registry"
        ;;
    run) for last; do :; done; echo "$last" >"$s/started" ;;
    exec) if less slow; then exit 2; fi ;;
    tag) echo "$3 $2" >>"$s/tags" ;;
    push) echo "$2" >>"$s/pushed" ;;
    logs) ;;
    *) exit 2 ;;
esac
EOF
chmod +x "$WORK/bin/docker"

run() {
    local script=$1
    shift
    rm -rf "$WORK/state"
    mkdir "$WORK/state"
    printf '%s\n' $HAVE >"$WORK/state/registry"
    echo "${LIMITED:-0}" >"$WORK/state/limited"
    echo "${SLOW:-0}" >"$WORK/state/slow"
    : >"$WORK/state/started"
    : >"$WORK/state/pushed"
    code=0
    PATH="$WORK/bin:$PATH" FAKE_DOCKER="$WORK/state" PULL_PAUSE=0 READY_PAUSE=0 PUSH_PAUSE=0 \
        bash "$ROOT/$script" "$@" >"$WORK/out" 2>&1 || code=1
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

base() { run tests/ci/test_database.sh; }
started() { cat "$WORK/state/started"; }

HAVE="$OWN $GOOGLE $AMAZON" base
check "$code $(started)" "0 $OWN" "база берётся из своего хранилища"
check "$(grep -c '^pull' "$WORK/state/calls")" 1 "в чужие хранилища при этом не ходит"
HAVE="$GOOGLE $AMAZON" base
check "$code $(started)" "0 $GOOGLE" "своей копии нет — берётся чужая"
HAVE="$AMAZON" base
check "$code $(started)" "0 $AMAZON" "остался последний источник — берётся он"
HAVE="$OWN" LIMITED=4 base
check "$code $(started)" "0 $OWN" "после отказов по лимиту попытки повторяются"
HAVE="" base
check "$code $(started)" "1 " "образа нет нигде — ошибка"
HAVE="$OWN" SLOW=20 base
check "$code" 0 "база запускается не сразу — сценарий ждёт"
HAVE="$OWN" SLOW=1000 base
check "$code" 1 "база не запустилась — ошибка"

copy() { run .github/copy_test_image.sh "$OWN" "$GOOGLE" "$AMAZON"; }
HAVE="$GOOGLE $AMAZON" copy
check "$code $(cat "$WORK/state/tags") $(cat "$WORK/state/pushed")" "0 $OWN $GOOGLE $OWN" "копия снимается с первого источника"
HAVE="$AMAZON" copy
check "$code $(cat "$WORK/state/tags")" "0 $OWN $AMAZON" "первый источник отказал — берётся следующий"
HAVE="" copy
check "$code $(cat "$WORK/state/pushed")" "1 " "источники отказали — прежняя копия не меняется"

exit "$failed"
