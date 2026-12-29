#!/bin/bash
# 主機端：建映像、產生一次性帳密與憑證（放 target/fmlab，不進 git）、起 fmlab- 容器。
# 映像用 lab/net/docker 的 Dockerfile；只綁 127.0.0.1。
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../../.."
here=crates/fm-net/tests/ftp-docker
# 設了 FMNET_HOST 就是開在另一台（見 ../remote.sh），docker 一定要指過去，免得動到本機那一組。
if [ -n "$FMNET_HOST" ] && [ -z "$DOCKER_HOST" ]; then echo "設了 FMNET_HOST 也要設 DOCKER_HOST"; exit 1; fi
out=target/fmlab${FMNET_HOST:+-$FMNET_HOST}
mkdir -p $out
if [ ! -f $out/creds.env ]; then
  printf 'FM_USER=fm%s\nFM_PASS=%s\n' "$(openssl rand -hex 4)" "$(openssl rand -hex 16)" > $out/creds.env
fi
for n in a b; do
  [ -f $out/$n.crt ] || openssl req -x509 -newkey rsa:3072 -nodes -days 7 -subj "/CN=fmlab $n" \
     -addext "subjectAltName=DNS:localhost,IP:${FMNET_HOST:-127.0.0.1}" -keyout $out/$n.key -out $out/$n.crt 2>/dev/null
done
for t in vsftpd proftpd; do
  [ -n "$FMNET_HOST" ] && docker image inspect fmnet-$t:1 >/dev/null 2>&1 ||
    docker build -q --target $t -t fmnet-$t:1 lab/net/docker
done
run() { # 名稱 腳本 映像 -p...
  local name=$1 script=$2 img=$3; shift 3
  docker rm -f $name >/dev/null 2>&1 || true
  docker run -d --name $name --memory 512m $FMNET_OPTS ${FMNET_HOST:+-e FMNET_HOST=$FMNET_HOST} "$@" $img sleep infinity >/dev/null
  docker exec $name mkdir -p /fmlab
  for f in creds.env a.crt a.key b.crt b.key; do docker cp $out/$f $name:/fmlab/$f; done
  docker cp $script $name:/fmlab/start.sh
  docker exec $name sh /fmlab/start.sh
}
P() { echo -p 127.0.0.1:$1:$1; }
run fmnet-vsftpd $here/vsftpd.sh fmnet-vsftpd:1 $(P 42101-42110) $(P 42260-42269) $(P 42200-42239) $(P 42250-42259) $(P 42120-42120) $(P 42290-42294) \
  -p 127.0.0.1:43240-43249:42240-42249
run fmnet-proftpd lab/net/docker/proftpd-start.sh fmnet-proftpd:1 $(P 42111-42113) $(P 42300-42329)
docker ps --filter name=fmnet- --format '{{.Names}} {{.Status}}'
# ProFTPD 的 exp 也限速（切斷測試要傳得夠久）
docker exec fmnet-proftpd sh -c 'echo "TransferRate STOR,APPE 20000" >> /etc/proftpd-exp.conf; kill $(cat /run/proftpd/exp.pid); sleep 1; /usr/sbin/proftpd -c /etc/proftpd-exp.conf'
