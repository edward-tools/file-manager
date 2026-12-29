#!/bin/sh
# 容器裡：建測試帳號，起 SFTP（參數 sftp）或明確式 FTPS（參數 ftps）。帳密從 /creds.env 讀。
set -e
. /creds.env
id "$FM_USER" >/dev/null 2>&1 || useradd -m -s /bin/sh "$FM_USER"
echo "$FM_USER:$FM_PASS" | chpasswd
mkdir -p "/home/$FM_USER/fmit/dest" /run/sshd /var/run/vsftpd/empty
chown -R "$FM_USER": "/home/$FM_USER"
if [ "$1" = sftp ]; then
  ssh-keygen -A >/dev/null
  /usr/sbin/sshd -o PasswordAuthentication=yes
  exit 0
fi
cat > /etc/vsftpd-fmit.conf <<CONF
listen=YES
listen_port=43321
background=YES
anonymous_enable=NO
local_enable=YES
write_enable=YES
seccomp_sandbox=NO
isolate=NO
isolate_network=NO
secure_chroot_dir=/var/run/vsftpd/empty
pam_service_name=vsftpd
pasv_enable=YES
pasv_min_port=43330
pasv_max_port=43339
pasv_address=127.0.0.1
pasv_promiscuous=YES
ssl_enable=YES
rsa_cert_file=/a.crt
rsa_private_key_file=/a.key
force_local_logins_ssl=YES
force_local_data_ssl=YES
require_ssl_reuse=YES
ssl_tlsv1=NO
ssl_tlsv12=YES
ssl_tlsv13=YES
CONF
/usr/sbin/vsftpd /etc/vsftpd-fmit.conf
