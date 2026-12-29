#!/bin/bash
# 「自動」沒填埠的測試：同一台主機的 22 是 SSH、21 是 FTPS。只綁 127.0.0.1（22、21 要沒人用）。
# 跑法（另外要先跑 docker/up.sh 與 ftp-docker/up.sh）：
#   bash crates/fm-net/tests/auto-docker/up.sh
#   cargo test -p fm-net --test auto_real -- --ignored --test-threads=1
#   bash crates/fm-net/tests/auto-docker/down.sh
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
here=crates/fm-net/tests/auto-docker
out=target/fmauto
mkdir -p $out
if [ ! -f $out/creds.env ]; then
  printf 'FM_USER=fm%s\nFM_PASS=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" > $out/creds.env
fi
[ -f $out/a.crt ] || openssl req -x509 -newkey rsa:3072 -nodes -days 7 -subj "/CN=fmlab auto" \
   -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" -keyout $out/a.key -out $out/a.crt 2>/dev/null
docker build -q --target vsftpd -t fmnet-auto:1 lab/net/docker
docker rm -f fmnet-auto >/dev/null 2>&1 || true
docker run -d --name fmnet-auto --memory 512m -p 127.0.0.1:22:22 -p 127.0.0.1:21:21 \
  -p 127.0.0.1:42270-42279:42270-42279 fmnet-auto:1 sleep infinity >/dev/null
docker exec fmnet-auto mkdir -p /fmlab
for f in creds.env a.crt a.key; do docker cp $out/$f fmnet-auto:/fmlab/$f; done
docker cp $here/start.sh fmnet-auto:/fmlab/start.sh
docker exec fmnet-auto sh /fmlab/start.sh
docker ps --filter name=fmnet-auto --format '{{.Names}} {{.Ports}}'
