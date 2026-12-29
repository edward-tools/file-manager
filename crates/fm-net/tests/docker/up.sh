#!/bin/bash
# 起 SFTP 測試容器（只綁 127.0.0.1）。一次性帳密放 target/fmnet-sftp，不進 git。
# 跑法：
#   bash crates/fm-net/tests/docker/up.sh
#   cargo test -p fm-net --release --test sftp_real -- --ignored --test-threads=1 --nocapture
#   bash crates/fm-net/tests/docker/down.sh
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
# 設了 FMNET_HOST 就是開在另一台（見 ../remote.sh），docker 一定要指過去，免得動到本機那一組。
if [ -n "$FMNET_HOST" ] && [ -z "$DOCKER_HOST" ]; then echo "設了 FMNET_HOST 也要設 DOCKER_HOST"; exit 1; fi
out=target/fmnet-sftp${FMNET_HOST:+-$FMNET_HOST}
mkdir -p "$out"
if [ ! -f "$out/creds.env" ]; then
  printf 'FM_USER=fm%s\nFM_PASS=%s\nFM_PHRASE=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" "$(openssl rand -hex 12)" > "$out/creds.env"
fi
# 第二組沿用搬過去的映像，不在那台重新下載套件。
[ -n "$FMNET_HOST" ] && docker image inspect fmnet-sshd:1 >/dev/null 2>&1 ||
  docker build -q -t fmnet-sshd:1 crates/fm-net/tests/docker
docker rm -f fmnet-sshd >/dev/null 2>&1 || true
docker run -d --name fmnet-sshd --memory 512m $FMNET_OPTS -p 127.0.0.1:43122:22 -p 127.0.0.1:43123:23 -p 127.0.0.1:43124:24 -p 127.0.0.1:43125:25 fmnet-sshd:1 >/dev/null
docker cp "$out/creds.env" fmnet-sshd:/creds.env
docker exec fmnet-sshd sh /start.sh
rm -rf "$out/keys"
docker cp fmnet-sshd:/keys "$out/keys"
docker ps --filter name=fmnet- --format '{{.Names}} {{.Ports}}'
