#!/bin/sh
# 容器裡：測試帳號、FTPS（21）、SSH（22）。`sshd.sh on|off` 切換有沒有開 SFTP。
set -e
. /fmlab/creds.env
id "$FM_USER" >/dev/null 2>&1 || useradd -m -s /bin/sh "$FM_USER"
echo "$FM_USER:$FM_PASS" | chpasswd
mkdir -p /run/sshd /var/run/vsftpd/empty /var/log/fm
ssh-keygen -A >/dev/null
cat > /etc/vsftpd-auto.conf <<CONF
listen=YES
listen_ipv6=NO
listen_port=21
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
pasv_min_port=42270
pasv_max_port=42279
pasv_address=127.0.0.1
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
# 有加密（tls）與沒加密（plain）兩份，都在 21，`ftp.sh tls|plain` 切換。
sed -e '/^background=/d' -e '/^rsa_/d' -e '/^force_local_/d' -e '/^require_ssl_reuse/d' -e '/^ssl_tls/d' \
    -e 's/^ssl_enable=YES/ssl_enable=NO/' /etc/vsftpd-auto.conf > /etc/vsftpd-plain.conf
sed -i '/^background=/d' /etc/vsftpd-auto.conf
cp /etc/vsftpd-auto.conf /etc/vsftpd-tls.conf
echo 'background=NO' >> /etc/vsftpd-tls.conf
echo 'background=NO' >> /etc/vsftpd-plain.conf
cat > /fmlab/ftp.sh <<'SH'
#!/bin/sh
# 只停自己剛才起的那一個（照 pid 檔）。
if [ -f /run/ftp.pid ]; then
  kill "$(cat /run/ftp.pid)" 2>/dev/null || true
  sleep 1
fi
/usr/sbin/vsftpd "/etc/vsftpd-$1.conf" >/dev/null 2>&1 &
echo $! > /run/ftp.pid
sleep 1
SH
sh /fmlab/ftp.sh tls
sed '/^Subsystem/d' /etc/ssh/sshd_config > /etc/ssh/sshd_nosftp
printf 'PasswordAuthentication yes\nPidFile /run/sshd.pid\nPerSourcePenalties no\nLogLevel DEBUG1\n' > /etc/ssh/fm.conf
cat /etc/ssh/fm.conf /etc/ssh/sshd_nosftp > /etc/ssh/sshd_off
cat /etc/ssh/fm.conf /etc/ssh/sshd_config > /etc/ssh/sshd_on
cat > /fmlab/sshd.sh <<'SH'
#!/bin/sh
# 只停自己剛才起的那一個（照 pid 檔）。
if [ -f /run/sshd.pid ]; then
  kill "$(cat /run/sshd.pid)" 2>/dev/null || true
  sleep 1
fi
/usr/sbin/sshd -f "/etc/ssh/sshd_$1" -E "/var/log/fm/sshd-$1.log"
sleep 1
SH
sh /fmlab/sshd.sh on
