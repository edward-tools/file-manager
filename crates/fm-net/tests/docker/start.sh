#!/bin/sh
# 容器裡：建測試帳號與金鑰，起四個 sshd。帳密從 /creds.env 讀。
set -e
. /creds.env
id "$FM_USER" >/dev/null 2>&1 || useradd -m -s /bin/sh "$FM_USER"
echo "$FM_USER:$FM_PASS" | chpasswd
H=/home/$FM_USER
K=/keys
mkdir -p $K $H/.ssh /run/sshd /var/log/fm
ssh-keygen -q -t ed25519 -N '' -f $K/ed
ssh-keygen -q -t ed25519 -N "$FM_PHRASE" -f $K/enc
ssh-keygen -q -t rsa -b 3072 -N '' -m PEM -f $K/rsapem
ssh-keygen -q -t ecdsa -b 256 -N '' -f $K/ec
ssh-keygen -q -t ed25519 -N '' -f $K/forppk
ssh-keygen -q -t rsa -b 3072 -N '' -f $K/forppkenc
puttygen $K/forppk -O private -o $K/plain.ppk
printf '%s' "$FM_PHRASE" > /tmp/phrase
: > /tmp/empty
puttygen $K/forppkenc -O private -o $K/enc.ppk --old-passphrase /tmp/empty --new-passphrase /tmp/phrase
rm /tmp/phrase /tmp/empty
cat $K/*.pub > $H/.ssh/authorized_keys
# 這一把沒有放進 authorized_keys。
ssh-keygen -q -t ed25519 -N '' -f $K/stranger
chown -R "$FM_USER": $H/.ssh
ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/other_key
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | cut -d' ' -f2 > $K/hostfp
common="-o LogLevel=DEBUG1 -o MaxStartups=50 -o PerSourcePenalties=no"
/usr/sbin/sshd -E /var/log/fm/main.log $common -o PasswordAuthentication=yes
/usr/sbin/sshd -E /var/log/fm/kbd.log $common -p 23 -o PasswordAuthentication=no -o KbdInteractiveAuthentication=yes -o UsePAM=yes -o PidFile=/run/sshd-kbd.pid
/usr/sbin/sshd -E /var/log/fm/other.log $common -p 24 -o PasswordAuthentication=yes -h /etc/ssh/other_key -o PidFile=/run/sshd-other.pid
# 只准寫入、不准改名與刪除的伺服器。
/usr/sbin/sshd -E /var/log/fm/norename.log $common -p 25 -o PasswordAuthentication=yes -o "Subsystem=sftp internal-sftp -P rename,posix-rename,remove,rmdir" -o PidFile=/run/sshd-norename.pid
