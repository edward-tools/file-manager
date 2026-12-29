#!/bin/sh
# 在容器內跑：建測試帳號，起各種設定的 vsftpd
set -e
. /fmlab/creds.env
id "$FM_USER" >/dev/null 2>&1 || useradd -m -s /bin/sh "$FM_USER"
echo "$FM_USER:$FM_PASS" | chpasswd
mkdir -p /var/run/vsftpd/empty /var/log/fm
mk() { # 名稱 埠 被動起 被動迄 加密(YES/NO) 憑證 要求沿用 隱含 同一位址上限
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
max_per_ip=$9
ssl_enable=$5
log_ftp_protocol=YES
xferlog_enable=YES
xferlog_std_format=NO
vsftpd_log_file=/var/log/fm/vsftpd-$1.log
dual_log_enable=NO
CONF
if [ "$5" = YES ]; then
cat >> /etc/vsftpd-$1.conf <<CONF
rsa_cert_file=/fmlab/$6.crt
rsa_private_key_file=/fmlab/$6.key
force_local_logins_ssl=YES
force_local_data_ssl=YES
require_ssl_reuse=$7
implicit_ssl=$8
ssl_tlsv1=NO
ssl_tlsv12=YES
ssl_tlsv13=YES
CONF
fi
/usr/sbin/vsftpd /etc/vsftpd-$1.conf
}
#  名稱       埠    被動        加密 憑證 沿用 隱含 上限
mk exp       42101 42200 42209 YES a YES NO  0
mk imp       42102 42210 42219 YES a YES YES 0
mk other     42103 42220 42224 YES b YES NO  0
mk plain     42104 42225 42229 NO  a NO  NO  0
mk limited   42105 42230 42239 NO  a NO  NO  2
# 這兩個的被動埠由測試程式中間轉送（慢線路、切斷）
mk relaytls  42106 42240 42244 YES a YES NO  0
mk relayraw  42108 42245 42249 NO  a NO  NO  0
# 不准改名與刪除（`550 Permission denied.`）；限速是為了取消得到一半
sed -e 's/^listen_port=.*/listen_port=42107/' -e 's/^pasv_min_port=.*/pasv_min_port=42255/' \
  -e 's/^pasv_max_port=.*/pasv_max_port=42259/' -e 's/vsftpd-plain.log/vsftpd-norename.log/' \
  /etc/vsftpd-plain.conf > /etc/vsftpd-norename.conf
printf 'cmds_denied=RNFR,RNTO,DELE\nlocal_max_rate=4000000\n' >> /etc/vsftpd-norename.conf
/usr/sbin/vsftpd /etc/vsftpd-norename.conf
# 可以改名、不准刪除：取代後舊檔的備份刪不掉
mk nodelete 42120 42290 42294 NO  a NO  NO  0
pkill -f vsftpd-nodelete.conf
echo 'cmds_denied=DELE' >> /etc/vsftpd-nodelete.conf
sleep 1
/usr/sbin/vsftpd /etc/vsftpd-nodelete.conf
# 整台只准一條連線
mk one      42109 42250 42254 NO  a NO  NO  0
pkill -f vsftpd-one.conf
echo max_clients=1 >> /etc/vsftpd-one.conf
/usr/sbin/vsftpd /etc/vsftpd-one.conf
# 沒有 MLST、清單不列點開頭的檔（連 `LIST -a` 也不列），`SIZE` 問得到
mk hidden   42110 42260 42269 NO  a NO  NO  0
pkill -f vsftpd-hidden.conf
echo 'hide_file={.*}' >> /etc/vsftpd-hidden.conf
sleep 1
/usr/sbin/vsftpd /etc/vsftpd-hidden.conf
# 切斷測試要傳得夠久才切得到
for name in exp plain; do
  pkill -f "vsftpd-$name.conf"
  echo local_max_rate=20000000 >> /etc/vsftpd-$name.conf
  sleep 1
  /usr/sbin/vsftpd /etc/vsftpd-$name.conf
done
