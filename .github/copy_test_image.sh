#!/usr/bin/env bash
set -euo pipefail

copy=${1:?}
shift
push=$(dirname "$0")/push_image.sh

for source in "$@"; do
    if docker pull "$source"; then
        docker tag "$source" "$copy"
        bash "$push" "$copy"
        echo "$copy — копия $source"
        exit 0
    fi
    echo "$source не скачался"
done
echo "образ не скачался ни из одного хранилища" >&2
exit 1
