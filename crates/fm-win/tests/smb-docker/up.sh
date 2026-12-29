#!/bin/bash
# 起 SMB 測試容器 fmlab-smb（只綁 127.0.0.1:44445）。一次性帳密每次新建，放 target/fmlab-smb，不進 git。
# 跑法（要 Windows 支援 net use /tcpport）：
#   bash crates/fm-win/tests/smb-docker/up.sh
#   cargo test -p fm-win --test smb_real -- --ignored --test-threads=1 --nocapture
#   bash crates/fm-win/tests/smb-docker/down.sh
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
out=target/fmlab-smb
mkdir -p "$out"
printf 'FM_USER=fm%s\nFM_PASS=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" > "$out/creds.env"
docker build -q -t fmlab-smb:1 crates/fm-win/tests/smb-docker
docker rm -f fmlab-smb >/dev/null 2>&1 || true
docker run -d --name fmlab-smb --memory 512m -p 127.0.0.1:44445:445 fmlab-smb:1 >/dev/null
docker cp "$out/creds.env" fmlab-smb:/creds.env
docker exec fmlab-smb sh /start.sh
docker ps --filter name=fmlab-smb --format '{{.Names}} {{.Ports}}'
