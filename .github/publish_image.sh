#!/usr/bin/env bash
set -euo pipefail

commit=$(git rev-parse "${1:-HEAD}^{commit}")
image=${IMAGE:?}
push=$(dirname "$0")/push_image.sh
checked="$image:check-$commit"

docker pull "$checked"
docker tag "$checked" "$image:sha-$commit"
bash "$push" "$image:sha-$commit"

current=""
if docker pull "$image:main"; then
    current=$(docker image inspect -f '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image:main")
fi
if [ -n "$current" ] && git cat-file -e "$current^{commit}" 2>/dev/null \
    && git merge-base --is-ancestor "$commit" "$current"; then
    echo "в main сборка $current, она не старше $commit, main не меняется"
    exit 0
fi

docker tag "$checked" "$image:main"
bash "$push" "$image:main"
echo "main указывает на сборку $commit"
