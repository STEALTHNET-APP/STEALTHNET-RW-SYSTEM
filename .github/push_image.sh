#!/usr/bin/env bash
set -euo pipefail

image=${1:?}
tries=3
pause=${PUSH_PAUSE:-15}

for try in $(seq 1 "$tries"); do
    if docker push "$image"; then
        exit 0
    fi
    echo "загрузка $image не прошла, попытка $try из $tries"
    if [ "$try" -lt "$tries" ]; then
        sleep "$((pause * try))"
    fi
done
exit 1
