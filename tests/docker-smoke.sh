#!/bin/sh
set -eu
image=${1:?pass local image tag}
platform=${2:?pass linux/arm64 or linux/amd64}
docker run --rm --platform "$platform" --read-only --network none \
  --cap-drop ALL --security-opt no-new-privileges --tmpfs /tmp:rw,mode=1777 \
  --entrypoint sh "$image" -ec '
    test "$(id -u)" -ne 0
    cd /tmp
    mkdir input destination
    echo sample > input/sample.jpg
    archiveferry doctor
    archiveferry plan --job job --destination destination input
    archiveferry migrate --job job
    archiveferry resume --job job
    archiveferry verify --job job
    archiveferry report --job job --format sha256 > sums
    cd destination
    sha256sum -c ../sums
  '
