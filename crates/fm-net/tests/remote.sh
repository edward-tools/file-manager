#!/bin/bash
# 把測試伺服器開在另一台 Linux 的 docker 上（只綁它自己的 127.0.0.1），用 ssh 通道接到本機的
# 另一個迴圈位址，埠號跟本機那一組相同也不會撞；不同位址可以同時開。`fmnet-auto` 不搬。
#
#   FMNET_SSH=帳號@主機 bash crates/fm-net/tests/remote.sh up   [sftp] [ftp] [dropbear]
#   FMNET_HOST=127.0.0.2 DOCKER_HOST=ssh://帳號@主機 cargo test -p fm-net --test ftp_engine -- --ignored --test-threads=1
#   FMNET_SSH=帳號@主機 bash crates/fm-net/tests/remote.sh down [sftp] [ftp] [dropbear]
#
# FMNET_HOST  本機用的位址，預設 127.0.0.2（第二台用 127.0.0.3）
# FMNET_CPUS  每個容器的 CPU 上限，例如 2；沒設不限
# 沒寫組名＝sftp ftp。
set -e
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../../.."
[ -n "$FMNET_SSH" ] || { echo "先設 FMNET_SSH=帳號@主機"; exit 1; }
export FMNET_HOST="${FMNET_HOST:-127.0.0.2}" DOCKER_HOST="ssh://$FMNET_SSH"
[ "$FMNET_HOST" != 127.0.0.1 ] || { echo "127.0.0.1 是本機那一組的"; exit 1; }
here=crates/fm-net/tests
network=fmnet-net
pid_file=target/fmnet-remote-$FMNET_HOST.pid
log=target/fmnet-remote-$FMNET_HOST.log

action=$1
shift || true
groups="${*:-sftp ftp}"
names=
for g in $groups; do
  case $g in
    sftp) names="$names fmnet-sshd" ;;
    ftp) names="$names fmnet-vsftpd fmnet-proftpd" ;;
    dropbear) names="$names fmnet-dropbear" ;;
    *) echo "不認得的組：$g"; exit 1 ;;
  esac
done
folder() { case $1 in sftp) echo docker ;; ftp) echo ftp-docker ;; dropbear) echo dropbear-docker ;; esac; }

case "$action" in
up)
  free=$(ssh -o BatchMode=yes "$FMNET_SSH" "awk '/^MemAvailable/{print int(\$2/1048576)}' /proc/meminfo")
  [ "$free" -ge 12 ] || { echo "那台可用記憶體只有 ${free} GB，不開"; exit 1; }
  [ -z "$(docker ps -a --filter name=fmnet- -q)" ] || { echo "那台已經有 fmnet- 容器，先 down"; exit 1; }
  docker network inspect $network >/dev/null 2>&1 || docker network create $network >/dev/null
  export FMNET_OPTS="--network $network ${FMNET_CPUS:+--cpus $FMNET_CPUS}"
  # 本機有現成的映像就搬過去；沒有的由各組的 up.sh 在那台建。
  for n in $names; do
    if ! docker image inspect $n:1 >/dev/null 2>&1 && DOCKER_HOST= docker image inspect $n:1 >/dev/null 2>&1; then
      DOCKER_HOST= docker save $n:1 | docker load
    fi
  done
  for g in $groups; do bash $here/$(folder $g)/up.sh; done
  forward=()
  for n in $names; do
    # 一行像 `22/tcp -> 127.0.0.1:43122`
    while read -r inner _ outer; do
      inner=${inner%/*} listen=${outer##*:}
      # Dropbear 的 22、21 在本機要維持原號（那台發佈成別的號碼）。
      if [ $n = fmnet-dropbear ] && [ "$inner" -le 22 ]; then listen=$inner; fi
      forward+=(-L "$FMNET_HOST:$listen:127.0.0.1:${outer##*:}")
    done < <(docker port $n | tr -d '\r')
  done
  nohup ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 \
    "${forward[@]}" "$FMNET_SSH" >$log 2>&1 &
  echo $! >$pid_file
  # 這些埠一接上伺服器就先說話。
  for g in $groups; do
    case $g in sftp) p=43122 ;; ftp) p=42101 ;; dropbear) p=21 ;; esac
    ok=
    for _ in $(seq 30); do
      if (exec 3<>/dev/tcp/$FMNET_HOST/$p && read -r -t 2 -u 3 _) 2>/dev/null; then ok=1; break; fi
      sleep 1
    done
    [ -n "$ok" ] || { echo "$FMNET_HOST:$p 不通"; cat $log; exit 1; }
  done
  echo "好了：$groups，$((${#forward[@]} / 2)) 個埠在 $FMNET_HOST"
  ;;
down)
  # 只關自己開的那一條通道。
  if [ -f $pid_file ]; then
    pid=$(cat $pid_file)
    if tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -qF -- "-L $FMNET_HOST:"; then kill "$pid"; fi
    rm -f $pid_file $log
  fi
  for g in $groups; do bash $here/$(folder $g)/down.sh || true; done
  # 還有別組的容器掛在上面時刪不掉，留給最後一次 down。
  docker network rm $network >/dev/null 2>&1 || true
  ;;
*)
  echo "用法：remote.sh up|down [sftp] [ftp] [dropbear]"; exit 1
  ;;
esac
