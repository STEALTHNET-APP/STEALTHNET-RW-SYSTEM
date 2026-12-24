#!/usr/bin/env bash
set -euo pipefail

listeners() {
    sudo ss -ltnpH '( sport = :80 or sport = :443 )'
}

for _ in $(seq 1 20); do
    busy=$(listeners)
    if [ -z "$busy" ]; then
        echo "порты 80 и 443 свободны"
        exit 0
    fi
    echo "порты заняты:"
    echo "$busy"
    for pid in $(printf '%s\n' "$busy" | grep -oE 'pid=[0-9]+' | cut -d= -f2 | sort -u); do
        unit=$(ps -o unit= -p "$pid" 2>/dev/null | tr -d ' ' || true)
        echo "процесс $pid, служба: ${unit:-нет}"
        case "$unit" in
            nginx.service | apache2.service | caddy.service | lighttpd.service | haproxy.service)
                sudo systemctl mask --now "$unit"
                ;;
        esac
    done
    sleep 2
done

echo "порты 80 и 443 не освободились" >&2
exit 1
