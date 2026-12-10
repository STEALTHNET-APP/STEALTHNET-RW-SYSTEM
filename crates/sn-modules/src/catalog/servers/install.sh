#!/bin/sh
set -eu

panel='{{PANEL}}'
version='{{VERSION}}'
sum_x86_64='{{SUM_X86_64}}'
sum_aarch64='{{SUM_AARCH64}}'

name=stealthnet-agent
binary=/usr/local/bin/$name
folder=/etc/$name
config=$folder/config
unit=/etc/systemd/system/$name.service
api=$panel/api/public/m/servers
where='Откройте в панели «Инфраструктура» → «Серверы», выберите сервер и нажмите «Команда установки».'
installed=
temp=

say() {
    printf '%s\n' "$*"
}

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

fetch() {
    curl -fsS --proto '=https' --connect-timeout 15 --max-time 180 "$@"
}

tidy() {
    [ -z "$temp" ] || rm -rf "$temp"
    rm -f "$binary.new" "$config.new"
    [ -n "$installed" ] || [ -e "$config" ] || rmdir "$folder" 2>/dev/null || :
}

erase() {
    systemctl disable --now "$name" >/dev/null 2>&1 || :
    rm -rf "$unit" "$binary" "$folder"
    systemctl daemon-reload >/dev/null 2>&1 || :
    systemctl reset-failed "$name" >/dev/null 2>&1 || :
}

words() {
    journalctl -q -o cat -u "$name" --since "@$started" 2>/dev/null || :
}

broken() {
    last=$(words | tail -n 5)
    [ -n "$installed" ] || erase
    fail "Служба агента не запустилась.${last:+
$last}"
}

service() {
    cat <<'UNIT'
[Unit]
Description=STEALTHNET server monitoring agent
After=network.target

[Service]
ExecStart=/usr/local/bin/stealthnet-agent
StandardInput=file:/etc/stealthnet-agent/config
StandardOutput=journal
StandardError=journal
Restart=always
RestartSec=30
RestartPreventExitStatus=78
DynamicUser=yes
CapabilityBoundingSet=
AmbientCapabilities=
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
ProtectProc=invisible
RestrictAddressFamilies=AF_INET AF_INET6 AF_NETLINK AF_UNIX
RestrictNamespaces=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
LockPersonality=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
SocketBindDeny=any
UMask=0077
MemoryMax=64M
TasksMax=16
CPUQuota=20%
Nice=10
OOMScoreAdjust=500

[Install]
WantedBy=multi-user.target
UNIT
}

main() {
    code=${1:-}

    [ "$(uname -s)" = Linux ] || fail 'Агент работает только на Linux.'
    [ "$(id -u)" -eq 0 ] || fail 'Нужны права root. Войдите на сервер как root или замените в команде «sh» на «sudo sh».'
    if ! command -v systemctl >/dev/null 2>&1 || [ ! -d /run/systemd/system ]; then
        fail 'На этом сервере нет systemd, без него агент не установить.'
    fi
    release=$(systemctl --version 2>/dev/null | sed -n '1s/^systemd \([0-9]*\).*/\1/p')
    [ "${release:-0}" -ge 239 ] || fail "На сервере слишком старый systemd${release:+ ($release)}, нужен 239 или новее."
    for tool in curl sha256sum; do
        command -v "$tool" >/dev/null 2>&1 || fail "На сервере нет программы $tool. Установите её и повторите команду."
    done
    case $(uname -m) in
        x86_64 | amd64) arch=x86_64 sum=$sum_x86_64 ;;
        aarch64 | arm64) arch=aarch64 sum=$sum_aarch64 ;;
        *) fail "Для процессора $(uname -m) агента нет, нужен x86_64 или ARM64." ;;
    esac
    [ -n "$sum" ] || fail 'В этой сборке панели нет агента для процессора этого сервера. Обновите панель.'

    if [ -s "$config" ] && [ -f "$unit" ]; then
        installed=yes
    fi
    if [ -z "$code" ] && [ -z "$installed" ]; then
        fail "В команде нет кода. $where"
    fi

    trap tidy EXIT
    trap 'exit 1' HUP INT TERM
    temp=$(mktemp -d)
    fetch -o "$temp/agent" "$api/agent/$arch" || fail "Агент не скачался с $panel. Проверьте, что адрес открывается с этого сервера, и повторите команду."
    printf '%s  %s\n' "$sum" "$temp/agent" | sha256sum -c - >/dev/null 2>&1 || fail 'Агент скачался с ошибкой. Повторите команду.'
    mkdir -p "${binary%/*}"
    cp "$temp/agent" "$binary.new"
    chmod 0755 "$binary.new"
    "$binary.new" --version >/dev/null 2>&1 || fail 'Агент на этом сервере не запускается.'

    if [ -n "$code" ]; then
        mkdir -p "$folder"
        chmod 0700 "$folder"
        answer=0
        printf '%s' "$code" | (umask 077 && fetch --data-binary @- "$api/enroll" >"$config.new") || answer=$?
        case $answer in
            0) ;;
            22) fail "Панель не приняла код: он одноразовый и действует час. $where" ;;
            *) fail "Панель $panel не отвечает. Повторите команду." ;;
        esac
        grep -q '^token=' "$config.new" || fail "Ответ панели не похож на настройки агента. $where"
        mv -f "$config.new" "$config"
    fi
    mv -f "$binary.new" "$binary"
    service >"$unit"
    chmod 0644 "$unit"
    if command -v restorecon >/dev/null 2>&1; then
        restorecon "$binary" "$unit" "$config" >/dev/null 2>&1 || :
    fi

    started=$(date +%s)
    systemctl daemon-reload || broken
    systemctl enable "$name" >/dev/null 2>&1 || broken
    systemctl restart "$name" || broken
    word=
    tries=0
    while [ "$tries" -lt 40 ] && [ -z "$word" ]; do
        tries=$((tries + 1))
        sleep 1
        systemctl is-active --quiet "$name" || broken
        word=$(words | grep '^панель' | tail -n 1)
    done

    case $word in
        '') say "Агент $version установлен и запущен, данные появятся в панели в течение минуты." ;;
        'панель принимает данные') say "Готово: агент $version работает, панель получает данные." ;;
        *) fail "Агент $version установлен, но данные до панели пока не доходят: $word" ;;
    esac
    say "Удалить агент: systemctl disable --now $name; rm -rf $unit $binary $folder; systemctl daemon-reload"
}

main "$@"
