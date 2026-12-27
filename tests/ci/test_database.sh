#!/usr/bin/env bash
set -euo pipefail

pause=${PULL_PAUSE:-5}
name=sn-test-postgres
sources=(
    ghcr.io/stealthnet-app/stealthnet-rw-system:test-postgres-16
    mirror.gcr.io/library/postgres:16-alpine
    public.ecr.aws/docker/library/postgres:16-alpine
)

image=""
for round in 1 2 3; do
    for source in "${sources[@]}"; do
        if docker pull --quiet "$source"; then
            image=$source
            break 2
        fi
        echo "$source не скачался, круг $round"
    done
    sleep "$((pause * round))"
done
if [ -z "$image" ]; then
    echo "образ базы не скачался ни из одного хранилища" >&2
    exit 1
fi

docker run -d --name "$name" -p 5432:5432 \
    -e POSTGRES_USER=postgres -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=sn_test \
    -e POSTGRES_INITDB_ARGS="-c max_locks_per_transaction=256 -c fsync=off -c synchronous_commit=off -c full_page_writes=off" \
    "$image"

for _ in $(seq 1 60); do
    if docker exec "$name" pg_isready -h 127.0.0.1 -U postgres -d sn_test; then
        echo "база для тестов готова, образ $image"
        exit 0
    fi
    sleep "${READY_PAUSE:-1}"
done
echo "база для тестов не запустилась" >&2
docker logs "$name" >&2
exit 1
