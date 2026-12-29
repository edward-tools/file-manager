#!/bin/sh
# 只刪 up.sh 建的兩個容器與一次性帳密。
cd "$(dirname "$0")/../../../.." || exit 1
docker rm -f fmit-sftp fmit-ftps >/dev/null 2>&1
rm -rf target/fmit
