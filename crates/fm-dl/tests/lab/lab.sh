#!/usr/bin/env bash
# 真網站的下載測試場：在一台有 Docker 的 Linux 主機開 nginx、Apache、Caddy，
# 只綁那台自己的 127.0.0.1，這台用 ssh 通道接過來。在 Git Bash 執行。
#
#   FMLAB_SSH=帳號@主機 bash lab.sh up | down | status
#
# 只建立、只刪除名稱以 fmdlab- 開頭的東西；不裝套件、不用 sudo。
set -euo pipefail

: "${FMLAB_SSH:?請設定 FMLAB_SSH=帳號@主機}"
export DOCKER_HOST="ssh://$FMLAB_SSH"
export MSYS_NO_PATHCONV=1

HERE="$(cd "$(dirname "$0")" && pwd)"
STATE="$HERE/../../../../target/fmdlab"
PORTS="44100 44101 44102 44103 44104 44105"
NGINX=nginx:1.28.0-alpine
HTTPD=httpd:2.4.65-alpine
CADDY=caddy:2.10.2-alpine
NET=fmdlab-net
DATA=fmdlab-data

# docker cp 要本機的 Windows 路徑。
local_path() { cygpath -w "$1"; }

stop_tunnel() {
    [ -f "$STATE/tunnel.pid" ] || return 0
    local pid
    pid="$(cat "$STATE/tunnel.pid")"
    # PID 可能已經被別的程式用掉：確認是 ssh 才停。
    if [ -r "/proc/$pid/cmdline" ] && tr '\0' ' ' <"/proc/$pid/cmdline" | grep -q 'ssh.*44100'; then
        kill "$pid"
    fi
    rm -f "$STATE/tunnel.pid"
}

down() {
    stop_tunnel
    local names
    names="$(docker ps -a --filter 'name=^fmdlab-' --format '{{.Names}}')"
    for name in $names; do
        docker rm -f "$name" >/dev/null
    done
    if docker volume inspect "$DATA" >/dev/null 2>&1; then
        docker volume rm "$DATA" >/dev/null
    fi
    if docker network inspect "$NET" >/dev/null 2>&1; then
        docker network rm "$NET" >/dev/null
    fi
}

# create 名稱 記憶體 映像 [其他 docker create 參數...]
create() {
    local name="$1" memory="$2" image="$3"
    shift 3
    docker create --name "$name" --memory "$memory" --memory-swap "$memory" \
        --network "$NET" -v "$DATA:/data" "$@" "$image" >/dev/null
}

up() {
    local free
    free="$(ssh -o BatchMode=yes "$FMLAB_SSH" "awk '/^MemAvailable/ {print int(\$2/1024)}' /proc/meminfo")"
    if [ "$free" -lt 12288 ]; then
        echo "對方可用記憶體只有 ${free} MB，不到 12 GB，不開。" >&2
        exit 1
    fi
    down
    mkdir -p "$STATE"
    docker network create "$NET" >/dev/null
    docker volume create "$DATA" >/dev/null

    create fmdlab-gen 256m "$NGINX"
    docker cp "$(local_path "$HERE/gen.sh")" fmdlab-gen:/data/gen.sh
    docker rm fmdlab-gen >/dev/null
    docker run --rm --name fmdlab-gen --memory 512m --network none -v "$DATA:/data" \
        "$NGINX" sh /data/gen.sh
    docker run --rm --name fmdlab-gen --memory 64m --network none -v "$DATA:/data" \
        "$NGINX" cat /data/SHA256SUMS >"$STATE/SHA256SUMS"

    create fmdlab-nginx 512m "$NGINX" -p 127.0.0.1:44100:80
    docker cp "$(local_path "$HERE/nginx.conf")" fmdlab-nginx:/etc/nginx/nginx.conf

    create fmdlab-httpd 384m "$HTTPD" -p 127.0.0.1:44101:80 -p 127.0.0.1:44102:81 --tmpfs /tmp
    docker cp "$(local_path "$HERE/httpd.conf")" fmdlab-httpd:/usr/local/apache2/conf/httpd.conf

    create fmdlab-caddy 384m "$CADDY" -p 127.0.0.1:44103:8080 -p 127.0.0.1:44104:8443
    docker cp "$(local_path "$HERE/Caddyfile")" fmdlab-caddy:/etc/caddy/Caddyfile

    # 延遲與掉包只做在這一個容器：唯讀借用主機的 tc（映像裡沒有）。
    create fmdlab-netem 256m "$NGINX" -p 127.0.0.1:44105:80 --cap-add NET_ADMIN \
        -v /usr/lib/x86_64-linux-gnu:/hostlib:ro -v /usr/sbin/tc:/hosttc:ro
    docker cp "$(local_path "$HERE/netem.conf")" fmdlab-netem:/etc/nginx/nginx.conf

    docker start fmdlab-nginx fmdlab-httpd fmdlab-caddy fmdlab-netem >/dev/null
    docker exec fmdlab-netem /hostlib/ld-linux-x86-64.so.2 --library-path /hostlib \
        /hosttc qdisc add dev eth0 root netem delay 200ms loss 2%

    local forwards=()
    for port in $PORTS; do
        forwards+=(-L "127.0.0.1:$port:127.0.0.1:$port")
    done
    nohup ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 \
        "${forwards[@]}" "$FMLAB_SSH" >"$STATE/tunnel.log" 2>&1 &
    echo "$!" >"$STATE/tunnel.pid"
    sleep 3
    if ! kill -0 "$(cat "$STATE/tunnel.pid")" 2>/dev/null; then
        cat "$STATE/tunnel.log" >&2
        exit 1
    fi
    status
}

status() {
    docker ps -a --filter 'name=^fmdlab-' --format '{{.Names}} {{.Status}}'
    for port in 44100 44101 44103 44105; do
        /c/Windows/System32/curl.exe -s -o NUL -m 20 -w "127.0.0.1:$port %{http_code}\n" \
            "http://127.0.0.1:$port/page.html" || true
    done
}

case "${1:-}" in
up) up ;;
down) down ;;
status) status ;;
*)
    echo "用法：FMLAB_SSH=帳號@主機 bash lab.sh up|down|status" >&2
    exit 2
    ;;
esac
