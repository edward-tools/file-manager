#!/bin/bash
# 只依名稱刪自己的容器與映像，以及一次性帳密。
cd "$(dirname "$0")/../../../.."
# 設了 FMNET_HOST 就是開在別台（見 ../remote.sh），docker 一定要指過去，免得動到本機那一組。
if [ -n "$FMNET_HOST" ] && [ -z "$DOCKER_HOST" ]; then echo "設了 FMNET_HOST 也要設 DOCKER_HOST"; exit 1; fi
docker rm -f fmnet-dropbear
docker rmi fmnet-dropbear:1
rm -rf target/fmdropbear${FMNET_HOST:+-$FMNET_HOST}
