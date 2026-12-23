#!/usr/bin/env bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
failed=0

mkdir -p "$WORK/bin" "$WORK/repo"
cat >"$WORK/bin/docker" <<'EOF'
#!/bin/sh
set -eu
s=$FAKE_DOCKER
echo "$*" >>"$s/calls"
rev() { sed -n "s|^$2 ||p" "$s/$1" | tail -n 1; }
put() { { grep -v "^$2 " "$s/$1" || true; echo "$2 $3"; } >"$s/$1.new"; mv "$s/$1.new" "$s/$1"; }
case "$1" in
    pull) r=$(rev registry "$2"); [ -n "$r" ] || exit 1; put local "$2" "$r" ;;
    tag) put local "$3" "$(rev local "$2")" ;;
    push)
        left=$(cat "$s/broken")
        if [ "$left" -gt 0 ]; then
            echo "$((left - 1))" >"$s/broken"
            echo "unknown blob" >&2
            exit 1
        fi
        put registry "$2" "$(rev local "$2")"
        ;;
    image) rev local "$5" ;;
    *) exit 2 ;;
esac
EOF
chmod +x "$WORK/bin/docker"

git() { command git -C "$WORK/repo" -c user.name=ci -c user.email=ci@example.com "$@"; }
git init -q
for name in A B C D; do
    git commit -q --allow-empty -m "$name"
done
A=$(git rev-parse HEAD~3)
C=$(git rev-parse HEAD~1)
D=$(git rev-parse HEAD)
git checkout -q -b side "$A"
git commit -q --allow-empty -m S
S=$(git rev-parse HEAD)
git checkout -q -
UNKNOWN=0000000000000000000000000000000000000001

run() {
    rm -rf "$WORK/state"
    mkdir "$WORK/state"
    : >"$WORK/state/local"
    : >"$WORK/state/calls"
    echo "${BROKEN:-0}" >"$WORK/state/broken"
    printf '%s\n' "$@" >"$WORK/state/registry"
    (cd "$WORK/repo" && PATH="$WORK/bin:$PATH" FAKE_DOCKER="$WORK/state" PUSH_PAUSE=0 IMAGE=img bash "$ROOT/.github/publish_image.sh" "$C") >"$WORK/out" 2>&1
}

check() {
    local want_main=$1 want_sha=$2 what=$3
    local got_main got_sha
    got_main=$(sed -n 's/^img:main //p' "$WORK/state/registry")
    got_sha=$(sed -n "s/^img:sha-$C //p" "$WORK/state/registry")
    if [ "$got_main" = "$want_main" ] && [ "$got_sha" = "$want_sha" ]; then
        echo "ok: $what"
    else
        echo "НЕ ТАК: $what (main=$got_main, sha=$got_sha)"
        cat "$WORK/out"
        failed=1
    fi
}

run "img:check-$C $C"
check "$C" "$C" "main ещё нет — main и sha получают проверенную сборку"

run "img:check-$C $C" "img:main $A"
check "$C" "$C" "в main сборка старше — main переходит на проверенную"

run "img:check-$C $C" "img:main $D"
check "$D" "$C" "в main сборка новее — main остаётся, sha выложен"

run "img:check-$C $C" "img:main $C"
check "$C" "$C" "в main уже эта сборка — ничего не ломается"

run "img:check-$C $C" "img:main $S"
check "$C" "$C" "в main сборка с другой ветки — main переходит на проверенную"

run "img:check-$C $C" "img:main $UNKNOWN"
check "$C" "$C" "в main сборка незнакомого коммита — main переходит на проверенную"

BROKEN=2 run "img:check-$C $C" "img:main $A"
check "$C" "$C" "две загрузки подряд сорвались — третья попытка выкладывает сборку"

if BROKEN=3 run "img:check-$C $C" "img:main $A"; then
    echo "НЕ ТАК: три сорванные загрузки не остановили выпуск"
    failed=1
fi
check "$A" "" "три загрузки подряд сорвались — main не меняется"

if run "img:main $A"; then
    echo "НЕ ТАК: без проверенной сборки скрипт не упал"
    failed=1
fi
check "$A" "" "без проверенной сборки main и sha не трогаются"

exit "$failed"
