#!/bin/sh
# 容器裡：測試帳號、FTPS（21）、Dropbear（22，沒有 sftp-server）。帳密從 /fmlab/creds.env 讀。
set -e
. /fmlab/creds.env
id "$FM_USER" >/dev/null 2>&1 || useradd -m -s /bin/sh "$FM_USER"
echo "$FM_USER:$FM_PASS" | chpasswd
mkdir -p /var/run/vsftpd/empty /var/log/fm /etc/dropbear
cat > /etc/vsftpd-fm.conf <<CONF
listen=YES
listen_ipv6=NO
listen_port=21
background=NO
anonymous_enable=NO
local_enable=YES
write_enable=YES
seccomp_sandbox=NO
isolate=NO
isolate_network=NO
secure_chroot_dir=/var/run/vsftpd/empty
pam_service_name=vsftpd
pasv_enable=YES
pasv_min_port=42280
pasv_max_port=42289
pasv_address=${FMNET_HOST:-127.0.0.1}
ssl_enable=YES
rsa_cert_file=/fmlab/a.crt
rsa_private_key_file=/fmlab/a.key
force_local_logins_ssl=YES
force_local_data_ssl=YES
require_ssl_reuse=YES
ssl_tlsv1=NO
ssl_tlsv12=YES
ssl_tlsv13=YES
CONF
/usr/sbin/vsftpd /etc/vsftpd-fm.conf >/var/log/fm/vsftpd.log 2>&1 &
dropbearkey -t ed25519 -f /etc/dropbear/host_ed25519 >/dev/null 2>&1
/usr/sbin/dropbear -F -E -r /etc/dropbear/host_ed25519 -p 22 >/var/log/fm/dropbear.log 2>&1 &
sleep 1
