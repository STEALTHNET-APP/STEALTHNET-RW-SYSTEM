#!/usr/bin/env bash
set -euo pipefail
mirror=https://mirror.gcr.io
config=/etc/docker/daemon.json
draft=$(mktemp)
trap 'rm -f "$draft"' EXIT

docker logout >/dev/null 2>&1 || true
sudo docker logout >/dev/null 2>&1 || true

{ sudo cat "$config" 2>/dev/null || true; } |
    jq -s --arg mirror "$mirror" '(.[0] // {}) + {"registry-mirrors": [$mirror]}' >"$draft"
sudo install -m 644 "$draft" "$config"
sudo systemctl restart docker

used=$(docker info --format '{{index .RegistryConfig.Mirrors 0}}')
echo "образы Docker Hub берутся через $used"
test "${used%/}" = "$mirror"
