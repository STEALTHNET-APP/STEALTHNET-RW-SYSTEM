#!/usr/bin/env bash
set -euo pipefail

url=$1
token=$2
module=$3
auth="Authorization: Bearer $token"
work=$(mktemp -d)
port=3128
login="ci-proxy-user"
word="ci-proxy-word"
host=$(hostname -I | awk '{print $1}')

python3 "$(dirname "$0")/connect_proxy.py" "$port" "$work/proxy.log" "$login:$word" &
proxy=$!
trap 'kill "$proxy" 2>/dev/null || true' EXIT

die() {
    echo "module proxy: $1" >&2
    cat "$work"/* >&2 || true
    sudo docker logs --tail 40 "sn-mod-$module" >&2 || true
    exit 1
}

settings() {
    curl -fsS -o "$work/settings.json" -H "$auth" -X PUT -H 'content-type: application/json' \
        -d "{\"enabled\":$1,\"server\":\"http://$host:$port\",\"username\":\"$login\",\"password\":\"$2\",\"routes\":[\"mail\"]}" \
        "$url/api/admin/settings/proxy" || die "settings"
}

switch() {
    curl -sS -o "$work/switch.json" -w '%{http_code}' -H "$auth" -X PUT -H 'content-type: application/json' \
        -d "{\"enabled\":$1}" "$url/api/admin/ext-modules/$module/proxy"
}

field() {
    curl -fsS -H "$auth" "$url/api/admin/ext-modules/$module/runtime" > "$work/runtime.json"
    python3 -c 'import json, sys
value = json.load(open(sys.argv[1]))
for key in sys.argv[2].split("."):
    value = (value or {}).get(key)
print(json.dumps(value, ensure_ascii=False).strip("\""))' "$work/runtime.json" "$1"
}

settled() {
    for _ in $(seq 1 60); do
        case "$(field job.state)" in
            done) return 0 ;;
            failed|rolled_back) die "job failed" ;;
        esac
        sleep 2
    done
    die "job is stuck"
}

ask() {
    printf 'CONNECT %s HTTP/1.1\r\nHost: %s\r\n\r\n' "$2" "$2" \
        | sudo docker exec -i "$1" nc -w 25 stealthnet-panel 8081 2>/dev/null || true
}

expect() {
    ask "$1" "$2" > "$work/answer.txt"
    head -n 1 "$work/answer.txt" | grep -q "^HTTP/1.1 $3 " || die "$2 from $1: expected $3"
}

environment() {
    sudo docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "sn-mod-$module" | cat > "$work/env.txt"
}

grep -q '"module_proxy":true' <<< "$(sudo cat /var/lib/stealthnet-rw/ipc/status/helper.json)" || die "helper"
environment
! grep -qi '_proxy=' "$work/env.txt" || die "proxy is on by default"
[ "$(field proxy.on)" = false ] || die "switch is on by default"
[ "$(field proxy.problem)" = no_proxy ] || die "no proxy is not reported"
[ "$(switch true)" = 422 ] || die "switched without a proxy"
expect "sn-mod-$module" example.com:443 403

settings true "$word"
[ "$(switch true)" = 200 ] || die "switch on"
settled
environment
grep -qx 'HTTPS_PROXY=http://stealthnet-panel:8081' "$work/env.txt" || die "HTTPS_PROXY is missing"
! grep -q "$word\|$login" "$work/env.txt" "$work/switch.json" "$work/runtime.json" || die "proxy login leaked"
[ "$(field proxy.on)" = true ] || die "switch is off"

expect "sn-mod-$module" example.com:443 200
grep -q hello-through-proxy "$work/answer.txt" || die "nothing came through the tunnel"
grep -Eq '^ok CONNECT [0-9a-f.:]+:443 |^ok CONNECT \[[0-9a-f:]+\]:443 ' "$work/proxy.log" || die "the proxy did not get an address"
for target in 169.254.169.254:443 127.0.0.1:443 postgres:443 stealthnet-panel:443 "$host:443" example.com:22; do
    expect "sn-mod-$module" "$target" 403
done
[ "$(grep -c '' "$work/proxy.log")" = 1 ] || die "a closed address reached the proxy"
field proxy.denied.text | grep -q 'порт 22' || die "the refusal is not shown"

network=$(sudo docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{println $name}}{{end}}' "sn-mod-$module" | head -n 1)
sudo docker run -d --name ci-stranger --network "$network" busybox:1.36 sleep 600 >/dev/null
expect ci-stranger example.com:443 403
sudo docker rm -f ci-stranger >/dev/null

settings true "wrong-$word"
expect "sn-mod-$module" example.com:443 502
field proxy.denied.text > "$work/denied.txt"
! grep -q "$word\|$login" "$work/denied.txt" || die "proxy login leaked"
app=$(cd /opt/stealthnet-rw/deploy && sudo docker compose ps -q app)
sudo docker logs "$app" 2>&1 | cat > "$work/app.log"
! grep -q "$word\|$login" "$work/app.log" || die "proxy login leaked to the log"

settings false "$word"
expect "sn-mod-$module" example.com:443 503
[ "$(switch false)" = 200 ] || die "switch off"
settled
environment
! grep -qi '_proxy=' "$work/env.txt" || die "HTTPS_PROXY is left"
expect "sn-mod-$module" example.com:443 403
echo "module proxy: ok"
