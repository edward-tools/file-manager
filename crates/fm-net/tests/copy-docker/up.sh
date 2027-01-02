#!/bin/bash
# 遠端同機複製、搜尋、大小用的測試伺服器（只綁 127.0.0.1）。一次性帳密放 target/fmit-copy，不進 git。
# 跑法：
#   bash crates/fm-net/tests/copy-docker/up.sh
#   cargo test -p fm-net --test copy_real -- --ignored --test-threads=1
#   bash crates/fm-net/tests/copy-docker/down.sh
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
here=crates/fm-net/tests/copy-docker
out=target/fmit-copy
mkdir -p $out
if [ ! -f $out/creds.env ]; then
  printf 'FM_USER=fm%s\nFM_PASS=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" > $out/creds.env
fi
[ -f $out/a.crt ] || openssl req -x509 -newkey rsa:3072 -nodes -days 7 -subj "/CN=fmit copy" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" -keyout $out/a.key -out $out/a.crt 2>/dev/null
docker build -q -t fmit-copy:1 $here
docker rm -f fmit-copy >/dev/null 2>&1 || true
ports="-p 127.0.0.1:44122:22 -p 127.0.0.1:44123:23 -p 127.0.0.1:44125:25 -p 127.0.0.1:44221-44269:44221-44269"
docker run -d --name fmit-copy --memory 512m $ports fmit-copy:1 >/dev/null
docker exec fmit-copy mkdir -p /fmit
for f in creds.env a.crt a.key; do docker cp $out/$f fmit-copy:/fmit/$f; done
docker exec fmit-copy sh /start.sh
docker cp fmit-copy:/fmit/hostfp $out/hostfp
docker ps --filter name=fmit-copy --format '{{.Names}} {{.Status}}'
