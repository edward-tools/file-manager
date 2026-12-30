#!/bin/sh
# 在容器裡產生測試檔（全部是亂數，沒有真資料）。
set -eu
cd /data

head -c 1073741824 /dev/urandom >big.bin
head -c 67108864 /dev/urandom >mid.bin
head -c 8388608 /dev/urandom >small.bin
cp mid.bin change.bin

{
    echo '<!doctype html><meta charset="utf-8"><title>test</title>'
    i=0
    while [ "$i" -lt 2000 ]; do
        echo "<p>測試網頁第 $i 行</p>"
        i=$((i + 1))
    done
} >page.html

mkdir -p gzip
cp page.html gzip/page.html
head -c 1048576 small.bin >gzip/data.bin
cp gzip/data.bin gzip/archive.tar
gzip -9 -c gzip/page.html >gzip/page.html.gz
gzip -1 -c gzip/data.bin >gzip/data.bin.gz
gzip -1 -c gzip/archive.tar >gzip/archive.tar.gz

mkdir -p 中文資料夾
cp small.bin '中文資料夾/中文檔案.bin'
cp small.bin '中文資料夾/中文 檔案 (1).bin'
# 路徑是 Big5 位元組的舊網站：資料夾 /big5/，檔名「中文.bin」。
mkdir -p big5
cp small.bin "big5/$(printf '\244\244\244\345').bin"

# 要放原始 Big5 位元組的設定行（「許功蓋」的第二個位元組都是反斜線）。
b5name="$(printf '\263\134\245\134\273\134')"
b5path="$(printf '\244\244\244\345')"
{
    printf 'location = /cd/big5 { add_header Content-Disposition '\''attachment; filename="%s.bin"'\''; alias /data/small.bin; }\n' "$b5name"
    printf 'location = /r/big5 { return 302 "/big5/%s.bin"; }\n' "$b5path"
} >big5.conf

# Apache 沒有大小可給的回應（分塊）用 CGI。
mkdir -p cgi
cat >cgi/mid.bin <<'CGI'
#!/bin/sh
printf 'Content-Type: application/octet-stream\n\n'
cat /data/mid.bin
CGI
chmod 755 cgi/mid.bin

# Apache 沒有內建的每個位址連線上限：用 CGI 佔位子，超過 4 個同時就回 403。
mkdir -p limit
cat >limit/mid.bin <<'CGI'
#!/bin/sh
held=
for i in 1 2 3 4; do
    eval "exec 9>/tmp/slot$i"
    if flock -n 9; then
        held=1
        break
    fi
done
if [ -z "$held" ]; then
    printf 'Status: 403\nContent-Type: text/plain\n\nbusy\n'
    exit 0
fi
size=67108864
from=0
to=$((size - 1))
status=200
case "${HTTP_RANGE:-}" in
bytes=*)
    asked=${HTTP_RANGE#bytes=}
    from=${asked%-*}
    end=${asked#*-}
    [ -n "$end" ] && to=$end
    status=206
    ;;
esac
printf 'Status: %s\nContent-Type: application/octet-stream\nETag: "lab1"\n' "$status"
[ "$status" = 206 ] && printf 'Content-Range: bytes %s-%s/%s\n' "$from" "$to" "$size"
printf 'Content-Length: %s\n\n' $((to - from + 1))
tail -c +$((from + 1)) /data/mid.bin | head -c $((to - from + 1))
CGI
chmod 755 limit/mid.bin

: >nobody.htpasswd
sha256sum big.bin mid.bin small.bin page.html gzip/data.bin gzip/archive.tar.gz >SHA256SUMS
chmod -R a+rX /data
