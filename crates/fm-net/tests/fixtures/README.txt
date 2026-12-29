tls.rs 憑證驗證測試用。只有公開的憑證，私鑰產生後就刪掉了。
root.der：測試用驗證根（不寫進 Windows 憑證庫）。
good.der：root 簽的，localhost／127.0.0.1，2026 到 2100。
expired.der：同上但 2025-01-01 就過期。
good.der 到期前不用重做。
