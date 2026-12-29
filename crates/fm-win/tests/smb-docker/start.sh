#!/bin/sh
# 容器內：建一次性帳號與共用（只放測試自己的檔），起 smbd。
set -e
. /creds.env
adduser -D -H "$FM_USER"
mkdir -p /share
printf 'fm test\n' > /share/open.txt
chown -R "$FM_USER" /share
cat > /etc/samba/smb.conf <<CONF
[global]
  server role = standalone server
  map to guest = never
  disable netbios = yes
  load printers = no
[fmshare]
  path = /share
  read only = no
  valid users = $FM_USER
CONF
printf '%s\n%s\n' "$FM_PASS" "$FM_PASS" | smbpasswd -s -a "$FM_USER" >/dev/null
smbd -D
