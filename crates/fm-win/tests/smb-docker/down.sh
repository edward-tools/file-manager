#!/bin/bash
# 只依名稱刪自己的容器與映像
docker rm -f fmlab-smb
docker rmi fmlab-smb:1
rm -rf "$(dirname "$0")/../../../../target/fmlab-smb"
