#!/bin/sh
# 容器裡：建測試帳號，起三個 sshd 與四個 vsftpd。帳密從 /fmit/creds.env 讀。
set -e
. /fmit/creds.env
id "$FM_USER" >/dev/null 2>&1 || useradd -m -s /bin/sh "$FM_USER"
echo "$FM_USER:$FM_PASS" | chpasswd
mkdir -p /run/sshd /var/log/fm /var/run/vsftpd/empty
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | cut -d' ' -f2 > /fmit/hostfp
common="-o LogLevel=DEBUG1 -o MaxStartups=50 -o PerSourcePenalties=no -o PasswordAuthentication=yes -o UsePAM=yes"
sftpd() { # 名稱 埠 internal-sftp 的參數
  /usr/sbin/sshd -E /var/log/fm/$1.log $common -p $2 -o PidFile=/run/sshd-$1.pid -o "Subsystem=sftp internal-sftp $3"
}
# 全部功能（copy-data、posix-rename）。
sftpd full 22 ""
# 只有基本 SFTP：沒有任何擴充指令。
sftpd basic 23 "-P copy-data,posix-rename,hardlink,statvfs,fstatvfs,fsync,lsetstat,limits,expand-path,users-groups-by-id,home-directory"
# 不准改名（可以刪）。
sftpd norename 25 "-P rename,posix-rename"

mk() { # 名稱 埠 被動起 被動迄 加密(YES/NO)
cat > /etc/vsftpd-$1.conf <<CONF
listen=YES
listen_ipv6=NO
listen_port=$2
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
pasv_min_port=$3
pasv_max_port=$4
pasv_address=10.255.255.1
pasv_promiscuous=YES
idle_session_timeout=900
ssl_enable=$5
CONF
if [ "$5" = YES ]; then
cat >> /etc/vsftpd-$1.conf <<CONF
rsa_cert_file=/fmit/a.crt
rsa_private_key_file=/fmit/a.key
force_local_logins_ssl=YES
force_local_data_ssl=YES
require_ssl_reuse=YES
ssl_tlsv1=NO
ssl_tlsv12=YES
ssl_tlsv13=YES
CONF
fi
}
run() { /usr/sbin/vsftpd /etc/vsftpd-$1.conf; }
mk plain 44221 44230 44239 NO; run plain
mk tls 44222 44240 44249 YES; run tls
# 整台只准一條連線
mk one 44223 44250 44254 NO; echo max_clients=1 >> /etc/vsftpd-one.conf; run one
# 不准改名
mk norename 44224 44255 44259 NO; echo 'cmds_denied=RNFR,RNTO' >> /etc/vsftpd-norename.conf; run norename
# 限速：取消與斷線要傳得夠久才切得到
mk slow 44225 44260 44269 NO; echo local_max_rate=4000000 >> /etc/vsftpd-slow.conf; run slow
