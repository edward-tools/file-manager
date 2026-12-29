FROM debian:sid-slim@sha256:519babd7eb8bea95d110bfcd2c322c1a4ddb453dcba0aec454073917eec5d28a
ENV DEBIAN_FRONTEND=noninteractive
# `--no-install-recommends`：dropbear-bin 建議安裝 sftp-server，這裡就是要沒有。
RUN apt-get update && apt-get install -y --no-install-recommends dropbear-bin vsftpd openssl
COPY start.sh /start.sh
CMD ["sleep", "infinity"]
