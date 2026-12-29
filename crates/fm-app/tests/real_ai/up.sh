#!/bin/bash
# 「AI 經管道操作真伺服器」的測試容器（只綁 127.0.0.1）。一次性帳密放 target/fmit，不進 git。
# 跑法：
#   bash crates/fm-app/tests/real_ai/up.sh
#   cargo build -p fm-net
#   cargo test -p fm-app --test real_ai -- --ignored real_servers --nocapture
#   bash crates/fm-app/tests/real_ai/down.sh
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
out=target/fmit
mkdir -p $out
if [ ! -f $out/creds.env ]; then
  printf 'FM_USER=fm%s\nFM_PASS=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" > $out/creds.env
fi
[ -f $out/a.crt ] || openssl req -x509 -newkey rsa:3072 -nodes -days 7 -subj "/CN=fmit" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" -keyout $out/a.key -out $out/a.crt 2>/dev/null
# 沿用 fm-net 測試的映像；沒有才建。
docker image inspect fmnet-sshd:1 >/dev/null 2>&1 || docker build -q -t fmnet-sshd:1 crates/fm-net/tests/docker
docker image inspect fmnet-vsftpd:1 >/dev/null 2>&1 || docker build -q --target vsftpd -t fmnet-vsftpd:1 lab/net/docker
run() { # 名稱 映像 -p...
  local name=$1 img=$2; shift 2
  docker rm -f $name >/dev/null 2>&1 || true
  docker run -d --name $name --memory 512m "$@" $img sleep infinity >/dev/null
  docker cp $out/creds.env $name:/creds.env
  docker cp crates/fm-app/tests/real_ai/start.sh $name:/start.sh
}
run fmit-sftp fmnet-sshd:1 -p 127.0.0.1:43322:22
docker exec fmit-sftp sh /start.sh sftp
ftp=(-p 127.0.0.1:43321:43321)
for port in $(seq 43330 43339); do ftp+=(-p 127.0.0.1:$port:$port); done
run fmit-ftps fmnet-vsftpd:1 "${ftp[@]}"
docker cp $out/a.crt fmit-ftps:/a.crt
docker cp $out/a.key fmit-ftps:/a.key
docker exec fmit-ftps sh /start.sh ftps
docker ps --filter name=fmit- --format '{{.Names}} {{.Ports}}'
