#!/bin/sh
# A local Docker Samba server, a real macOS SMB client, and a server-side hash check.
set -eu
[ "$(uname -s)" = Darwin ]
root=$(git rev-parse --show-toplevel)
binary=${ARCHIVEFERRY_BIN:-"$root/target/release/archiveferry"}
lab=$(mktemp -d)
container=
mounted=false
cleanup() {
    if [ "$mounted" = true ]; then
        /sbin/umount "$lab/share" || { echo "Test share still mounted at $lab/share" >&2; return 1; }
    fi
    if [ -n "$container" ]; then docker stop "$container" >/dev/null; fi
    rm -rf "$lab"
}
trap cleanup EXIT
mkdir "$lab/share" "$lab/source"
cp "$root/tests/fixtures/red-16x16.jpg" "$lab/source/test.jpg"
echo '{"title":"test.jpg","photoTakenTime":{"timestamp":"946684800"}}' > "$lab/source/test.jpg.json"
docker build -q -t archiveferry-test-smb:local "$root/tests/smb" >/dev/null
container=$(docker run -d --rm -p 127.0.0.1::445 --tmpfs /scratch:rw,mode=1777,size=64m archiveferry-test-smb:local)
port=$(docker port "$container" 445/tcp | cut -d: -f2)
for attempt in 1 2 3 4 5; do
    if /sbin/mount_smbfs -N -o nobrowse,nopassprompt "//guest:@127.0.0.1:$port/scratch" "$lab/share"; then
        mounted=true
        break
    fi
    sleep 1
done
[ "$mounted" = true ]
"$binary" plan --job "$lab/job" --destination "$lab/share" "$lab/source"
"$binary" migrate --job "$lab/job"
"$binary" restore-date --job "$lab/job" --media 1
"$binary" resume --job "$lab/job"
"$binary" verify --job "$lab/job"
"$binary" report --job "$lab/job" --format sha256 > "$lab/sums"
docker exec -i "$container" sh -ec 'cd /scratch && sha256sum -c -' < "$lab/sums"
