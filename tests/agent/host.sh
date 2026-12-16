#!/bin/bash
set -Eeuo pipefail

name=stealthnet-agent
panel=${PANEL:?PANEL}
password=${PASSWORD:?PASSWORD}
email=${EMAIL:-owner@example.com}
work=$(mktemp -d)
jar=$work/token
trap 'rm -rf "$work"' EXIT
trap 'echo "FAIL: line $LINENO" >&2' ERR

stop() {
    echo "FAIL: $*" >&2
    journalctl -u "$name" --no-pager -n 40 >&2 || true
    exit 1
}

call() {
    local method=$1 path=$2 body=${3:-}
    local args=(-fsS -X "$method" -H "Authorization: Bearer $(cat "$jar")")
    [ -z "$body" ] || args+=(-H 'content-type: application/json' -d "$body")
    curl "${args[@]}" "$panel$path"
}

value() {
    python3 -c 'import json, sys
data = json.load(sys.stdin)
for key in sys.argv[1].split("."):
    data = data[int(key)] if key.isdigit() else data[key]
print(data)' "$1"
}

state() {
    call GET /api/admin/m/servers/status | value servers.0.state
}

files() {
    find /etc /usr /opt /root /boot /srv /home /var -xdev \
        \( -path /var/log -o -path /var/cache -o -path /var/tmp -o -path /var/lib/docker -o -path /var/lib/containerd \
        -o -path /var/lib/systemd/timers -o -path /var/lib/systemd/random-seed -o -path /home/runner -o -path /opt/hostedtoolcache \
        -o -path '/var/lib/waagent*' -o -path '/var/lib/cloud*' -o -path /var/lib/stealthnet-rw -o -path /var/lib/apt \
        -o -path /var/lib/snapd -o -path /var/lib/update-notifier -o -path '*/__pycache__' \) -prune \
        -o -printf '%p %y %m %U:%G\n' 2>/dev/null | sort || true
}

system() {
    echo '== accounts'
    cut -d: -f1 /etc/passwd /etc/group /etc/shadow | sort
    echo '== units'
    systemctl list-unit-files --no-legend --no-pager | awk '{ print $1, $2 }' | grep -Ev '\.(scope|mount|swap)|^(run|snap|docker)-' | sort
    echo '== listening'
    ss -Hltn | awk '{ print $1, $4 }' | sort
    ss -Hlun | awk '{ split($4, part, ":"); port = part[length(part)]; if (port < 32768) print $1, $4 }' | sort
    echo '== firewall'
    nft list ruleset 2>/dev/null | sed 's/packets [0-9]* bytes [0-9]*//' || true
    iptables-save 2>/dev/null | sed '/^#/d; s/\[[0-9:]*\]//' || true
    echo '== traffic control'
    tc qdisc show 2>/dev/null || true
    echo '== network'
    ip -br addr 2>/dev/null | awk '{ print $1, $3 }' || true
    ip route 2>/dev/null || true
    echo '== kernel'
    sysctl -a 2>/dev/null | grep -E '^(net\.ipv[46]\.(conf|tcp|ip_)|net\.core|net\.netfilter\.nf_conntrack_max|vm\.|kernel\.(pid_max|sched))' \
        | grep -Ev 'stable_secret|max_newidle_lb_cost|nf_conntrack_count|mtu_expires|tcp_available|addr_gen' || true
    echo '== cron'
    cat /etc/crontab /etc/cron.d/* /var/spool/cron/crontabs/* 2>/dev/null || true
}

snapshot() {
    files >"$work/$1.files"
    system >"$work/$1.system" 2>/dev/null
}

code=$(curl -sS -o "$work/login.json" -w '%{http_code}' -H 'content-type: application/json' \
    -d "{\"email\":\"$email\",\"password\":\"$password\"}" "$panel/api/admin/auth/login")
[ "$code" = 200 ] || stop "sign-in answered $code"
value token <"$work/login.json" >"$jar"

public=$panel/api/public/m/servers
for path in install agent/x86_64; do
    [ "$(curl -s -o /dev/null -w '%{http_code}' "$public/$path")" = 404 ] || stop "$path answers while the module is off"
done
for path in enroll report; do
    [ "$(curl -s -o /dev/null -w '%{http_code}' -d '{}' "$public/$path")" = 404 ] || stop "$path answers while the module is off"
done
call PATCH /api/admin/modules/servers '{"enabled":true}' >/dev/null
for arch in x86_64 aarch64; do
    curl -fsS -o "$work/$arch" "$public/agent/$arch"
    [ "$(head -c 4 "$work/$arch" | tail -c 3)" = ELF ] || stop "no agent for $arch in the image"
done

snapshot before
call POST /api/admin/m/servers/add '{"name":"CI"}' >"$work/add.json"
command=$(value command <"$work/add.json")
id=$(value id <"$work/add.json")
secret=${command##* }
echo "installing: ${command%% *} …"

if bash -c "${command%"$secret"}AAAA-AAAA-AAAA" >"$work/wrong.log" 2>&1; then stop 'a wrong code was accepted'; fi
grep -q 'не приняла код' "$work/wrong.log" || stop "unclear refusal: $(cat "$work/wrong.log")"
[ ! -e /etc/$name ] && [ ! -e /usr/local/bin/$name ] && [ ! -e /etc/systemd/system/$name.service ] || stop 'a refused installation left files'

bash -c "$command" | tee "$work/install.log"
grep -q 'панель получает данные' "$work/install.log" || stop 'the installer did not see the first report'
systemctl is-active --quiet "$name" || stop 'the service does not run'
for _ in $(seq 1 30); do
    if [ "$(state)" = ok ]; then break; fi
    sleep 2
done
[ "$(state)" = ok ] || stop "the panel shows $(state)"
call GET /api/admin/m/servers/status | python3 -c 'import json, sys
server = json.load(sys.stdin)["servers"][0]
last = server["last"]
for key in ("cpu", "mem_used", "mem_total", "disk_used", "disk_total", "rx", "tx", "uptime", "tcp"):
    assert last[key] is not None, key
assert 0 <= last["cpu"] <= 100 and 0 < last["mem_used"] <= last["mem_total"] and 0 < last["disk_used"] <= last["disk_total"]
assert server["system"]["cores"] >= 1 and server["system"]["os"], server["system"]
print("report:", server["system"], last)'

pid=$(systemctl show -p MainPID --value "$name")
grep -E '^(Uid|Cap|NoNewPrivs|Seccomp:)' "/proc/$pid/status"
[ "$(awk '/^Uid:/ { print ($2 && $3 && $4 && $5) ? "user" : "root" }' "/proc/$pid/status")" = user ] || stop 'the agent runs as root'
[ "$(awk '/^Cap(Inh|Prm|Eff|Bnd|Amb):/ && $2 !~ /^0+$/ { print $1 }' "/proc/$pid/status")" = '' ] || stop 'the agent has capabilities'
grep -q '^NoNewPrivs:.1$' "/proc/$pid/status" || stop 'the agent may gain privileges'
grep -q '^Seccomp:.2$' "/proc/$pid/status" || stop 'system calls are not filtered'
if ss -Hlntup | grep -q "\"$name\""; then stop 'the agent listens on a port'; fi
if nsenter -t "$pid" -m sh -c 'echo x > /etc/agent-check' 2>/dev/null; then stop 'the agent can write to /etc'; fi
if nsenter -t "$pid" -m sh -c 'ls /root/* /home/* 2>/dev/null' | grep -q .; then stop 'the agent sees home folders'; fi
[ "$(stat -c '%a %U:%G' /etc/$name)" = '700 root:root' ] || stop 'the folder with the token is open'
[ "$(stat -c '%a %U:%G' /etc/$name/config)" = '600 root:root' ] || stop 'the file with the token is open'
token=$(sed -n 's/^token=//p' /etc/$name/config)
[ "${#token}" -eq 68 ] || stop 'the token looks wrong'
for where in "/proc/$pid/cmdline" "/proc/$pid/environ"; do
    if grep -aqF "$token" "$where"; then stop "the token is visible in $where"; fi
done
if ps -eo args | grep -v grep | grep -qF "$token"; then stop 'the token is visible in the process list'; fi
if journalctl -u "$name" --no-pager | grep -qE "sna_|$secret"; then stop 'a secret is in the journal'; fi
if systemctl show "$name" | grep -qE "sna_|$secret"; then stop 'a secret is in the unit'; fi
systemctl show -p MemoryCurrent -p CPUUsageNSec "$name"

cat >"$work/talk.py" <<'PY'
import socket, threading, time
server = socket.socket()
server.bind(("203.0.113.1", 443))
server.listen(1)
def serve():
    peer, _ = server.accept()
    while True:
        peer.sendall(b"x" * 100_000)
        time.sleep(0.1)
threading.Thread(target=serve, daemon=True).start()
client = socket.create_connection(("203.0.113.1", 443), source_address=("203.0.113.2", 0))
while client.recv(65536):
    pass
PY
cat >"$work/measure.sh" <<'NET'
ip link set lo up
ip addr add 203.0.113.1/32 dev lo
ip addr add 203.0.113.2/32 dev lo
python3 "$1" &
for _ in $(seq 1 100); do
    if ss -Htn state established 'sport = :443' | grep -q .; then break; fi
    sleep 0.1
done
sleep 1
runuser -u nobody -- "$2" --print 443 | tail -n 1
kill $!
NET
unshare -n bash "$work/measure.sh" "$work/talk.py" /usr/local/bin/$name >"$work/quality.json"
cat "$work/quality.json"
python3 - "$work/quality.json" <<'PY' || stop 'the agent did not measure a connection'
import json, sys
found = json.load(open(sys.argv[1]))
assert found["failed"] is False
[row] = found["rows"]
assert row[:3] == ["203.0.113.0", 1, 1] and row[3] > 0 and row[7] == 1 and row[9:] == [0, 0], row
PY
[ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" -d '{"rows":[]}' "$public/quality")" = 404 ] || stop 'measurements are accepted while they are off'
call PUT /api/admin/modules/servers/config '{"config":{"quality":"true"},"clear":[]}' >/dev/null
call PUT "/api/admin/m/servers/$id" '{"ports":[443]}' >/dev/null
[ "$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" -d '{"rows":[]}' "$public/quality")" = 200 ] || stop 'measurements are refused while they are on'
[ "$(call GET /api/admin/m/servers/quality | value servers.0.state)" = ok ] || stop 'the panel did not take the measurements'
call PUT /api/admin/modules/servers/config '{"config":{"quality":"false"},"clear":[]}' >/dev/null

snapshot during
{ diff "$work/before.files" "$work/during.files" || true; } | sed -n 's/^[<>] //p' | cut -d' ' -f1 | sort -u >"$work/added"
printf '%s\n' /etc/$name /etc/$name/config /etc/systemd/system/$name.service \
    /etc/systemd/system/multi-user.target.wants/$name.service /usr/local/bin/$name | sort >"$work/expected"
diff "$work/expected" "$work/added" || stop 'the agent changed files it should not touch'
diff <(grep -v "^$name" "$work/before.system") <(grep -v "^$name" "$work/during.system") || stop 'the agent changed the system'

bash -c "${command%"$secret"}" | sed 's/^/update: /'
[ "$(sed -n 's/^token=//p' /etc/$name/config)" = "$token" ] || stop 'an update replaced the token'

call POST "/api/admin/m/servers/$id/revoke" '{}' >/dev/null
systemctl restart "$name"
for _ in $(seq 1 20); do
    if journalctl -u "$name" --no-pager -n 20 | grep -q 'ответ 401'; then break; fi
    sleep 1
done
journalctl -u "$name" --no-pager -n 20 | grep -q 'ответ 401' || stop 'a revoked agent got no refusal'
systemctl is-active --quiet "$name" || stop 'a revoked agent must wait, not fail'

remove=$(sed -n "/^export const REMOVE_COMMAND/,/;\$/ s/^ *'\(.*\)';\$/\1/p" "$(dirname "$0")/../../web/src/admin/infra/servers.ts")
[ -n "$remove" ] || stop 'no removal command on the page'
bash -c "$remove"
snapshot after
diff "$work/before.files" "$work/after.files" || stop 'files were left behind'
diff "$work/before.system" "$work/after.system" || stop 'the system differs after removal'
if systemctl list-units --all --no-legend --no-pager | grep -q "$name"; then stop 'the unit is still listed'; fi
if systemctl cat "$name" >/dev/null 2>&1; then stop 'the unit is still known'; fi
if find /run /tmp /var/tmp /var/lib/private -name "*$name*" -not -path '/run/systemd/propagate/*' 2>/dev/null | grep -q .; then stop 'temporary files were left behind'; fi
call DELETE "/api/admin/m/servers/$id" >/dev/null
call PATCH /api/admin/modules/servers '{"enabled":false}' >/dev/null
[ "$(curl -s -o /dev/null -w '%{http_code}' "$public/install")" = 404 ] || stop 'the module is off but still answers'
echo 'OK: installed, ran without rights, removed without a trace'
