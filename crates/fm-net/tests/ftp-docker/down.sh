#!/bin/bash
# 只依名稱刪自己的容器與映像
# 設了 FMNET_HOST 就是開在另一台（見 ../remote.sh），docker 一定要指過去，免得動到本機那一組。
if [ -n "$FMNET_HOST" ] && [ -z "$DOCKER_HOST" ]; then echo "設了 FMNET_HOST 也要設 DOCKER_HOST"; exit 1; fi
docker rm -f fmnet-vsftpd fmnet-proftpd
docker rmi fmnet-vsftpd:1 fmnet-proftpd:1
rm -rf "$(dirname "$0")/../../../../target/fmlab${FMNET_HOST:+-$FMNET_HOST}"
