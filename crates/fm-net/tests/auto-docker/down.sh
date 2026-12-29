#!/bin/bash
# 只依名稱刪自己的容器與映像，以及一次性帳密。
cd "$(dirname "$0")/../../../.."
docker rm -f fmnet-auto
docker rmi fmnet-auto:1
rm -rf target/fmauto
