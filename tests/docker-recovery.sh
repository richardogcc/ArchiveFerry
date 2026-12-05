#!/bin/sh
# Constrain free space on a private destination and recover within the same mount.
set -eu
image=${1:?pass local image tag}
platform=${2:?pass linux/arm64 or linux/amd64}
docker run --rm --platform "$platform" --read-only --network none \
  --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /tmp:rw,mode=1777,size=32m --tmpfs /data:rw,mode=1777,size=8m \
  --entrypoint sh "$image" -ec '
    test "$(id -u)" -ne 0
    cd /tmp
    mkdir inputs
    dd if=/dev/zero of=inputs/a.jpg bs=1M count=1 status=none
    dd if=/dev/zero of=inputs/b.mov bs=1M count=4 status=none
    sha256sum inputs/* > original.sha256
    dd if=/dev/zero of=/data/reservation bs=1M count=5 status=none
    archiveferry plan --job job --destination /data inputs
    if archiveferry migrate --job job > progress.json 2> error.log; then exit 1; fi
    grep -q "insufficient destination space" error.log
    archiveferry report --job job > inventory.jsonl
    grep -q "\"state\":\"verified\"" inventory.jsonl
    grep -q "\"state\":\"failed\"" inventory.jsonl
    rm /data/reservation
    archiveferry resume --job job
    archiveferry verify --job job
    sha256sum -c original.sha256
    archiveferry report --job job --format sha256 > final.sha256
    cd /data
    sha256sum -c /tmp/final.sha256
  '
