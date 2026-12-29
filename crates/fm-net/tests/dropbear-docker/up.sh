#!/bin/bash
# 真的 Dropbear（沒裝 sftp-server）旁邊有 FTPS。只綁 127.0.0.1（22、21 要沒人用，不能跟 auto-docker 同時開）。
# 跑法：
#   bash crates/fm-net/tests/dropbear-docker/up.sh
#   cargo test -p fm-net --test dropbear_real -- --ignored --test-threads=1
#   bash crates/fm-net/tests/dropbear-docker/down.sh
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
here=crates/fm-net/tests/dropbear-docker
# 設了 FMNET_HOST 就是開在別台（見 ../remote.sh），docker 一定要指過去，免得動到本機那一組。
if [ -n "$FMNET_HOST" ] && [ -z "$DOCKER_HOST" ]; then echo "設了 FMNET_HOST 也要設 DOCKER_HOST"; exit 1; fi
out=target/fmdropbear${FMNET_HOST:+-$FMNET_HOST}
mkdir -p $out
if [ ! -f $out/creds.env ]; then
  printf 'FM_USER=fm%s\nFM_PASS=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" > $out/creds.env
fi
[ -f $out/a.crt ] || openssl req -x509 -newkey rsa:3072 -nodes -days 7 -subj "/CN=fmlab dropbear" \
   -addext "subjectAltName=DNS:localhost,IP:${FMNET_HOST:-127.0.0.1}" -keyout $out/a.key -out $out/a.crt 2>/dev/null
[ -n "$FMNET_HOST" ] && docker image inspect fmnet-dropbear:1 >/dev/null 2>&1 ||
  docker build -q -t fmnet-dropbear:1 $here
# 別台的 22 是它自己的 SSH：那邊改發佈 43022、43021，通道在本機接回 22、21。
ssh_port=22 ftp_port=21
[ -n "$FMNET_HOST" ] && ssh_port=43022 ftp_port=43021
docker rm -f fmnet-dropbear >/dev/null 2>&1 || true
docker run -d --name fmnet-dropbear --memory 512m $FMNET_OPTS ${FMNET_HOST:+-e FMNET_HOST=$FMNET_HOST} \
  -p 127.0.0.1:$ssh_port:22 -p 127.0.0.1:$ftp_port:21 \
  -p 127.0.0.1:42280-42289:42280-42289 fmnet-dropbear:1 sleep infinity >/dev/null
docker exec fmnet-dropbear mkdir -p /fmlab
for f in creds.env a.crt a.key; do docker cp $out/$f fmnet-dropbear:/fmlab/$f; done
docker exec fmnet-dropbear sh /start.sh
docker ps --filter name=fmnet-dropbear --format '{{.Names}} {{.Ports}}'
