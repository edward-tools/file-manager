#!/bin/bash
# 只刪自己的容器與映像，以及一次性帳密。
cd "$(dirname "$0")/../../../.."
docker rm -f fmit-copy
docker rmi fmit-copy:1
rm -rf target/fmit-copy
