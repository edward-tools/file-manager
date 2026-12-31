//! 真的 SFTP（OpenSSH 容器），透過 `fm-net.exe`。跑法見 `tests/docker/up.sh`。

mod client;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command as Run;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use client::*;
use fm_core::net::{
    Command, Decision, Event, FailKind, ItemState, Login, Question, RemoteKind, RemotePath,
    Servers, Site, Work, ai_text,
};
use fm_net::cred::{CredentialManager, Vault};
use sha2::{Digest, Sha256};

const PLAIN: u16 = 43122;
const KBD: u16 = 43123;
const OTHER_KEY: u16 = 43124;
/// 只准寫入、不准改名與刪除。
const NO_RENAME: u16 = 43125;
const MB: u64 = 1 << 20;

/// 測試伺服器在哪：沒設 `FMNET_HOST` 就是本機這一組（見 `remote.sh`）。
fn host() -> String {
    std::env::var("FMNET_HOST").unwrap_or_else(|_| "127.0.0.1".into())
}

/// 別台的那一組，帳密、金鑰依位址放在另一個資料夾。
fn lab(name: &str) -> PathBuf {
    let second = std::env::var("FMNET_HOST").map_or(String::new(), |h| format!("-{h}"));
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/{name}{second}"))
}

fn site(id: &str, port: u16, user: &str) -> Site {
    Site {
        host: host(),
        ..client::site(id, port, user)
    }
}

struct Env {
    dir: PathBuf,
    user: String,
    password: String,
    phrase: String,
    fingerprint: String,
}

impl Env {
    fn load() -> Self {
        let dir = lab("fmnet-sftp");
        let creds =
            std::fs::read_to_string(dir.join("creds.env")).expect("先跑 tests/docker/up.sh");
        let get = |key: &str| {
            creds
                .lines()
                .find_map(|l| l.strip_prefix(key).and_then(|l| l.strip_prefix('=')))
                .unwrap()
                .to_owned()
        };
        let fingerprint = std::fs::read_to_string(dir.join("keys/hostfp")).unwrap();
        Self {
            user: get("FM_USER"),
            password: get("FM_PASS"),
            phrase: get("FM_PHRASE"),
            fingerprint: fingerprint.trim().to_owned(),
            dir,
        }
    }

    fn home(&self) -> String {
        format!("/home/{}", self.user)
    }

    /// 已經信任主機、用金鑰登入的客戶端。
    fn client(&self, port: u16) -> Client {
        let mut site = site("fmnet-test-key", port, &self.user);
        site.login = Login::Key(self.dir.join("keys/ed"));
        site.trusted = Some(self.fingerprint.clone());
        Client::new(site)
    }
}

/// 在容器裡以測試帳號跑指令。
fn inside(env: &Env, script: &str) -> String {
    let out = Run::new("docker")
        .args(["exec", "-u", &env.user, "-w", &env.home(), "fmnet-sshd"])
        .args(["sh", "-c", script])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn root(script: &str) -> String {
    let out = Run::new("docker")
        .args(["exec", "fmnet-sshd", "sh", "-c", script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn auth_attempts(log: &str) -> u64 {
    root(&format!("grep -c userauth-request /var/log/fm/{log}.log"))
        .parse()
        .unwrap()
}

fn fresh(env: &Env, folder: &str) -> String {
    inside(env, &format!("rm -rf {folder} && mkdir {folder}"));
    format!("{}/{folder}", env.home())
}

/// 不能壓縮的測試資料。
fn make_file(path: &Path, size: u64, seed: u64) -> String {
    let mut file = std::fs::File::create(path).unwrap();
    let mut hash = Sha256::new();
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut block = vec![0u8; MB as usize];
    let mut left = size;
    while left > 0 {
        for word in block.chunks_mut(8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            word.copy_from_slice(&state.to_le_bytes()[..word.len()]);
        }
        let n = left.min(MB) as usize;
        file.write_all(&block[..n]).unwrap();
        hash.update(&block[..n]);
        left -= n as u64;
    }
    hex(&hash.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha(path: &Path) -> String {
    let mut file = std::fs::File::open(path).unwrap();
    let mut hash = Sha256::new();
    let mut block = vec![0u8; MB as usize];
    loop {
        let n = file.read(&mut block).unwrap();
        if n == 0 {
            return hex(&hash.finalize());
        }
        hash.update(&block[..n]);
    }
}

/// 本機資料夾裡 `name` 的半檔。
fn local_part(folder: &Path, name: &str) -> PathBuf {
    let prefix = format!("{name}.");
    std::fs::read_dir(folder)
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            file.starts_with(&prefix) && file.ends_with(".fmpart")
        })
        .expect("沒有半檔")
        .path()
}

fn remote_sha(env: &Env, path: &str) -> String {
    inside(env, &format!("sha256sum '{path}' | cut -d' ' -f1"))
}

/// 可以限速、可以中途切斷的本機轉送。
struct Proxy {
    port: u16,
    /// 每秒位元組；0 是不限。
    rate: Arc<AtomicU64>,
    /// 再傳這麼多就把所有連線切掉；每個數字用一次。
    cuts: Arc<Mutex<Vec<u64>>>,
    silence: Arc<Silence>,
    open: Arc<Mutex<Vec<TcpStream>>>,
    down: Arc<AtomicBool>,
}

/// 無聲中斷：TCP 不關，只是什麼都不再轉送。
#[derive(Default)]
struct Silence {
    on: AtomicBool,
    /// 恢復之後，之前的連線仍然是死的。
    epoch: AtomicU64,
    /// 再傳這麼多就開始。
    after: Mutex<Option<u64>>,
    since: Mutex<Option<Instant>>,
}

impl Silence {
    fn begin(&self) {
        *self.since.lock().unwrap() = Some(Instant::now());
        self.on.store(true, Ordering::SeqCst);
    }

    fn end(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.on.store(false, Ordering::SeqCst);
    }

    fn since(&self) -> Instant {
        self.since.lock().unwrap().expect("還沒中斷")
    }

    fn holds(&self, born: u64, n: u64) -> bool {
        let mut after = self.after.lock().unwrap();
        if let Some(left) = *after {
            *after = (left > n).then(|| left - n);
            if left <= n {
                self.begin();
            }
        }
        drop(after);
        self.on.load(Ordering::SeqCst) || born != self.epoch.load(Ordering::SeqCst)
    }
}

impl Proxy {
    fn new(to: u16) -> Self {
        let listener = TcpListener::bind((host().as_str(), 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let rate = Arc::new(AtomicU64::new(0));
        let cuts: Arc<Mutex<Vec<u64>>> = Arc::default();
        let open: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let silence: Arc<Silence> = Arc::default();
        let down: Arc<AtomicBool> = Arc::default();
        let (r, c, q) = (rate.clone(), cuts.clone(), silence.clone());
        let (kept, gone) = (open.clone(), down.clone());
        std::thread::spawn(move || {
            for near in listener.incoming() {
                let near = near.unwrap();
                if gone.load(Ordering::SeqCst) {
                    continue;
                }
                let far = TcpStream::connect((host().as_str(), to)).unwrap();
                open.lock()
                    .unwrap()
                    .extend([near.try_clone().unwrap(), far.try_clone().unwrap()]);
                for (mut from, mut to) in [
                    (near.try_clone().unwrap(), far.try_clone().unwrap()),
                    (far, near),
                ] {
                    let (rate, cuts, open) = (r.clone(), c.clone(), open.clone());
                    let (silence, born) = (q.clone(), q.epoch.load(Ordering::SeqCst));
                    std::thread::spawn(move || {
                        let mut buffer = vec![0u8; 8 * 1024];
                        while let Ok(n) = from.read(&mut buffer) {
                            if n == 0 {
                                break;
                            }
                            let cut = {
                                let mut cuts = cuts.lock().unwrap();
                                match cuts.first_mut() {
                                    Some(left) if *left <= n as u64 => {
                                        cuts.remove(0);
                                        true
                                    }
                                    Some(left) => {
                                        *left -= n as u64;
                                        false
                                    }
                                    None => false,
                                }
                            };
                            if cut {
                                for stream in open.lock().unwrap().drain(..) {
                                    let _ = stream.shutdown(Shutdown::Both);
                                }
                                break;
                            }
                            if silence.holds(born, n as u64) {
                                // 兩邊的通訊端都留著，不關。
                                loop {
                                    std::thread::sleep(Duration::from_secs(3600));
                                }
                            }
                            let rate = rate.load(Ordering::SeqCst);
                            if rate > 0 {
                                std::thread::sleep(Duration::from_secs_f64(n as f64 / rate as f64));
                            }
                            if to.write_all(&buffer[..n]).is_err() {
                                break;
                            }
                        }
                        let _ = to.shutdown(Shutdown::Write);
                    });
                }
            }
        });
        Self {
            port,
            rate,
            cuts,
            silence,
            open: kept,
            down,
        }
    }

    /// 伺服器離線：現有的連線切掉，新的也連不上。
    fn go_offline(&self) {
        self.down.store(true, Ordering::SeqCst);
        for stream in self.open.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

fn mbps(bytes: u64, took: Duration) -> f64 {
    bytes as f64 / MB as f64 / took.as_secs_f64()
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn identity_is_checked_before_any_secret_is_sent() {
    let fake = fake_home();
    let env = Env::load();

    // 第一次：問指紋；使用者的 known_hosts（這裡是假的）只拿來填 known。
    let public = root("cat /etc/ssh/ssh_host_ed25519_key.pub");
    std::fs::create_dir_all(fake.join(".ssh")).unwrap();
    for (content, expected) in [
        (String::new(), false),
        (format!("[{}]:{PLAIN} {public}\n", host()), true),
    ] {
        std::fs::write(fake.join(".ssh/known_hosts"), &content).unwrap();
        let mut client = Client::new(site("fmnet-test-first", PLAIN, &env.user));
        client.secrets = vec![env.password.clone()];
        client.list(None).unwrap();
        let Question::HostKey {
            fingerprint, known, ..
        } = &client.asked[0]
        else {
            panic!("第一個問的要是指紋：{:?}", client.asked);
        };
        assert_eq!(fingerprint, &env.fingerprint);
        assert_eq!(*known, expected);
        assert_eq!(client.site.trusted.as_ref(), Some(&env.fingerprint));
        assert_eq!(
            std::fs::read_to_string(fake.join(".ssh/known_hosts")).unwrap(),
            content
        );
    }

    // 主機金鑰換了：停下，伺服器沒收到任何帳密。
    let before = auth_attempts("other");
    let mut changed = site("fmnet-test-changed", OTHER_KEY, &env.user);
    changed.trusted = Some(env.fingerprint.clone());
    let mut client = Client::new(changed);
    client.secrets = vec![env.password.clone()];
    let (kind, message) = client.list(None).unwrap_err();
    assert_eq!(kind, FailKind::IdentityChanged, "{message}");
    assert!(message.contains("SHA256:"), "{message}");
    assert!(!ai_text(kind, &message).contains("SHA256:"));
    assert!(client.asked.is_empty(), "{:?}", client.asked);
    assert_eq!(client.secrets.len(), 1);
    client.shut_down();
    assert_eq!(auth_attempts("other"), before);
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn passwords_keys_and_the_credential_manager() {
    fake_home();
    let env = Env::load();
    let id = format!("fmnet-test-{}", std::process::id());
    let vault = CredentialManager;
    vault.delete(&id).unwrap();

    // 密碼錯三次。
    let mut wrong = site("fmnet-test-wrong", PLAIN, &env.user);
    wrong.trusted = Some(env.fingerprint.clone());
    let mut client = Client::new(wrong);
    client.secrets = vec!["nope-1".into(), "nope-2".into(), "nope-3".into()];
    client.remember = true;
    let (kind, message) = client.list(None).unwrap_err();
    assert_eq!(kind, FailKind::Login, "{message}");
    assert_eq!(client.asked.len(), 3);
    assert!(vault.read("fmnet-test-wrong").is_none());

    // 記住：成功後才寫；下次不問；紀錄與設定資料夾裡沒有密碼。
    let mut remembered = site(&id, PLAIN, &env.user);
    remembered.trusted = Some(env.fingerprint.clone());
    let mut client = Client::new(remembered.clone());
    client.secrets = vec![env.password.clone()];
    client.remember = true;
    client.list(None).unwrap();
    assert_eq!(
        fm_net::cred::unseal(&remembered, &vault.read(&id).unwrap())
            .unwrap()
            .as_str(),
        env.password
    );
    let file = client.state.join("small");
    std::fs::write(&file, b"x").unwrap();
    let folder = fresh(&env, "secrets");
    assert!(client.upload(&[&file], &folder).all_done());
    client.shut_down();
    remembered.remember = true;
    let mut again = Client::new(remembered);
    again.list(None).unwrap();
    assert!(again.asked.is_empty(), "{:?}", again.asked);
    again.servers.send(Command::Forget { site: id.clone() });
    again.list(None).unwrap();
    again.shut_down();
    assert!(vault.read(&id).is_none(), "認證管理員沒清乾淨");
    for text in client.log.iter().chain(&again.log) {
        assert!(!text.contains(&env.password), "事件裡有密碼");
    }
    for folder in [&client.state, &again.state] {
        for entry in walk(folder) {
            let bytes = std::fs::read(&entry).unwrap();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(&env.password),
                "{entry:?} 裡有密碼"
            );
        }
    }

    // 只開鍵盤互動的伺服器。
    let mut keyboard = site("fmnet-test-kbd", KBD, &env.user);
    keyboard.trusted = Some(env.fingerprint.clone());
    let mut client = Client::new(keyboard);
    client.secrets = vec!["nope".into(), env.password.clone()];
    client.list(None).unwrap();
    assert!(client.secrets.is_empty());

    // 各種金鑰。
    for (name, phrase) in [
        ("ed", false),
        ("enc", true),
        ("rsapem", false),
        ("ec", false),
        ("plain.ppk", false),
        ("enc.ppk", true),
    ] {
        let mut keyed = site("fmnet-test-key", PLAIN, &env.user);
        keyed.trusted = Some(env.fingerprint.clone());
        keyed.login = Login::Key(env.dir.join("keys").join(name));
        let mut client = Client::new(keyed);
        if phrase {
            client.secrets = vec!["wrong phrase".into(), env.phrase.clone()];
        }
        let listed = client.list(None);
        assert!(listed.is_ok(), "{name}: {listed:?}");
        assert_eq!(client.asked.len(), if phrase { 2 } else { 0 }, "{name}");
        println!("金鑰 {name} 通過");
    }
    let garbage = temp("key").join("garbage");
    std::fs::write(&garbage, "not a key").unwrap();
    let binary = temp("key").join("binary");
    std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
    for (path, secrets) in [
        (env.dir.join("keys/stranger"), Vec::new()),
        (
            env.dir.join("keys/enc"),
            vec!["a".into(), "b".into(), "c".into()],
        ),
        (garbage, Vec::new()),
        (env.dir.join("keys/missing"), Vec::new()),
        (binary, Vec::new()),
    ] {
        let mut keyed = site("fmnet-test-key", PLAIN, &env.user);
        keyed.trusted = Some(env.fingerprint.clone());
        keyed.login = Login::Key(path.clone());
        let mut client = Client::new(keyed);
        client.secrets = secrets;
        let (kind, message) = client.list(None).unwrap_err();
        let unreadable = path.ends_with("missing") || path.ends_with("binary");
        let expected = if unreadable {
            FailKind::KeyFile
        } else {
            FailKind::Login
        };
        assert_eq!(kind, expected, "{path:?}: {message}");
        let said = ai_text(kind, &message);
        assert!(
            !said.contains(path.to_str().unwrap()) && !said.contains(":\\"),
            "{said}"
        );
        println!("{:?}：{message}", path.file_name().unwrap());
    }
}

fn walk(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().is_dir() {
            files.extend(walk(&entry.path()));
        } else {
            files.push(entry.path());
        }
    }
    files
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn one_gigabyte_each_way() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "big");
    let local = temp("big");
    let source = local.join("giga.bin");
    let size = 1024 * MB;
    let expected = make_file(&source, size, 1);
    let mut client = env.client(PLAIN);
    client.list(None).unwrap();
    let up = client.upload(&[&source], &folder);
    assert!(up.all_done(), "{up:?}");
    assert_eq!(remote_sha(&env, &format!("{folder}/giga.bin")), expected);
    println!("上傳 1 GB：{:?}，{:.0} MB/s", up.took, mbps(size, up.took));
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    let down = client.download(&folder, "giga.bin", &out);
    assert!(down.all_done(), "{down:?}");
    assert_eq!(sha(&out.join("giga.bin")), expected);
    println!(
        "下載 1 GB：{:?}，{:.0} MB/s",
        down.took,
        mbps(size, down.took)
    );
    client.shut_down();
    inside(&env, "rm -rf big");
    std::fs::remove_dir_all(local).unwrap();
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn a_thousand_small_files_and_fifty_thousand_entries() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "small");
    let local = temp("small");
    let tree = local.join("files");
    std::fs::create_dir(&tree).unwrap();
    let hashes: Vec<String> = (0..1000)
        .map(|i| make_file(&tree.join(format!("{i:04}.bin")), 4096, 100 + i))
        .collect();
    let mut client = env.client(PLAIN);
    client.list(None).unwrap();
    let up = client.upload(&[&tree], &folder);
    assert!(up.all_done(), "{up:?}");
    println!("上傳 1,000 個 4 KB：{:?}", up.took);
    let summed = inside(&env, "cd small/files && sha256sum * | cut -d' ' -f1");
    assert_eq!(summed.lines().collect::<Vec<_>>(), hashes);
    assert_eq!(inside(&env, "find small -name '*.fmpart' | wc -l"), "0");
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    let down = client.download(&folder, "files", &out);
    assert!(down.all_done(), "{down:?}");
    println!("下載 1,000 個 4 KB：{:?}", down.took);
    for (i, hash) in hashes.iter().enumerate() {
        assert_eq!(&sha(&out.join(format!("files/{i:04}.bin"))), hash);
    }

    let many = fresh(&env, "many");
    inside(&env, "cd many && seq -f f%05g 50000 | xargs touch");
    let started = Instant::now();
    let id = client.id();
    client.servers.send(Command::List {
        id,
        site: client.site.id.clone(),
        path: RemotePath::parse(&many),
    });
    let (mut total, mut first) = (0, None);
    loop {
        match client.next() {
            Event::Entries { entries, .. } => {
                first.get_or_insert(started.elapsed());
                total += entries.len();
            }
            Event::Listed { .. } => break,
            Event::Failed { message, .. } => panic!("{message}"),
            _ => {}
        }
    }
    assert_eq!(total, 50_000);
    println!(
        "列 50,000 個：第一批 {:?}，全部 {:?}",
        first.unwrap(),
        started.elapsed()
    );
    client.shut_down();
    inside(&env, "rm -rf small many");
    std::fs::remove_dir_all(local).unwrap();
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn names_links_permissions_and_changes() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "ops");
    inside(
        &env,
        "cd ops && mkdir keep tree tree/sub && echo k > keep/precious && echo f > tree/sub/f \
         && ln -s ../keep tree/link && echo old > 'é 中文 檔.txt' && touch a:b 'x\ny' CON Case case",
    );
    let local = temp("ops");
    let mut client = env.client(PLAIN);
    client.list(Some(&folder)).unwrap();

    // 取代（posix-rename）與中文檔名。
    let file = local.join("é 中文 檔.txt");
    std::fs::write(&file, b"new").unwrap();
    let done = client.upload(&[&file], &folder);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(inside(&env, "cat 'ops/é 中文 檔.txt'"), "new");

    // 整個下載：怪名稱改名、控制字元與連結不下載、大小寫同名加編號。
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    let parent = env.home();
    let item = client.target(&parent, "ops");
    let done = client.work(
        Work::Download {
            items: vec![item],
            into: out.clone(),
        },
        Decision::KeepBoth,
    );
    assert!(done.all_done(), "{done:?}");
    let mut names: Vec<String> = std::fs::read_dir(out.join("ops"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    assert_eq!(names.len(), 7, "{names:?}");
    assert!(names.contains(&"a_b".to_owned()) && names.contains(&"_CON".to_owned()));
    assert!(!out.join("ops/tree/link").exists());

    // 下載取代：舊檔經由真的 `WindowsFileOps` 進資源回收筒。
    let over = temp("over");
    std::fs::write(over.join("é 中文 檔.txt"), b"fmnet-test old local file").unwrap();
    let done = client.download(&folder, "é 中文 檔.txt", &over);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(std::fs::read(over.join("é 中文 檔.txt")).unwrap(), b"new");
    assert_eq!(std::fs::read_dir(&over).unwrap().count(), 1);

    // 沒有權限。
    root(&format!(
        "mkdir -p {folder}/locked && chmod 700 {folder}/locked"
    ));
    let (kind, message) = client.list(Some(&format!("{folder}/locked"))).unwrap_err();
    assert_eq!(kind, FailKind::Denied, "{message}");
    let id = client.id();
    client.servers.send(Command::Prepare {
        id,
        site: client.site.id.clone(),
        work: Work::Upload {
            items: vec![file.clone()],
            into: RemotePath::parse(&format!("{folder}/locked")).unwrap(),
        },
        by_ai: false,
        grant: Vec::new(),
        exact: Vec::new(),
    });
    loop {
        match client.next() {
            Event::Failed { id: i, kind, .. } if i == id => {
                assert_eq!(kind, FailKind::Denied);
                break;
            }
            Event::Prepared { .. } => panic!("不該通過檢查"),
            _ => {}
        }
    }

    // 建資料夾、改名、搬、刪（連結只刪自己）。
    let done = client.work(
        Work::CreateFolder {
            parent: RemotePath::parse(&folder).unwrap(),
            name: "新資料夾".into(),
        },
        Decision::Skip,
    );
    assert!(done.all_done(), "{done:?}");
    let item = client.target(&folder, "Case");
    let done = client.work(
        Work::Rename {
            item,
            name: "renamed".into(),
        },
        Decision::Skip,
    );
    assert!(done.all_done(), "{done:?}");
    let item = client.target(&folder, "renamed");
    let done = client.work(
        Work::Move {
            items: vec![item],
            into: RemotePath::parse(&format!("{folder}/新資料夾")).unwrap(),
        },
        Decision::Skip,
    );
    assert!(done.all_done(), "{done:?}");
    let tree = client.target(&folder, "tree");
    assert_eq!(tree.kind, RemoteKind::Folder);
    let done = client.work(Work::Delete { items: vec![tree] }, Decision::Skip);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(inside(&env, "cat ops/keep/precious"), "k");
    assert_eq!(inside(&env, "ls -d ops/tree 2>/dev/null | wc -l"), "0");
    client.shut_down();
    root(&format!("rm -rf {folder}"));
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn a_hundred_kilobytes_per_second_is_not_an_error() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "slow");
    let local = temp("slow");
    let source = local.join("slow.bin");
    let size = 4 * MB;
    let expected = make_file(&source, size, 7);
    let proxy = Proxy::new(PLAIN);
    let mut client = env.client(proxy.port);
    client.list(None).unwrap();
    proxy.rate.store(100 * 1024, Ordering::SeqCst);
    let up = client.upload(&[&source], &folder);
    assert!(up.all_done(), "{up:?}");
    assert_eq!(remote_sha(&env, &format!("{folder}/slow.bin")), expected);
    println!("100 KB/s 上傳 4 MB：{:?}", up.took);
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    let down = client.download(&folder, "slow.bin", &out);
    assert!(down.all_done(), "{down:?}");
    assert_eq!(sha(&out.join("slow.bin")), expected);
    println!("100 KB/s 下載 4 MB：{:?}", down.took);

    // 取消要很快有反應。
    let again = local.join("again.bin");
    make_file(&again, size, 8);
    let (id, _, clashes) = client.prepare(Work::Upload {
        items: vec![again],
        into: RemotePath::parse(&folder).unwrap(),
    });
    client.start(id, Decision::Skip, clashes);
    loop {
        if let Event::Progress { progress, .. } = client.next()
            && progress.bytes_done > 0
        {
            break;
        }
    }
    let cancelled = Instant::now();
    client.servers.send(Command::Cancel { id });
    let done = client.finish(id, cancelled);
    assert!(done.cancelled, "{done:?}");
    println!("取消到結束：{:?}", done.took);
    assert!(done.took < Duration::from_secs(5));
    proxy.rate.store(0, Ordering::SeqCst);
    client.shut_down();
    inside(&env, "rm -rf slow");
    std::fs::remove_dir_all(local).unwrap();
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn a_cut_connection_is_continued() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "cut");
    let local = temp("cut");
    let source = local.join("cut.bin");
    let size = 64 * MB;
    let expected = make_file(&source, size, 9);
    let remote = format!("{folder}/cut.bin");
    let proxy = Proxy::new(PLAIN);
    let mut client = env.client(proxy.port);
    client.list(None).unwrap();
    inside(&env, "echo original > cut/cut.bin");

    // 切一次：自動重連接著傳。
    *proxy.cuts.lock().unwrap() = vec![20 * MB];
    let up = client.upload(&[&source], &folder);
    assert!(up.all_done(), "{up:?}");
    assert_eq!(remote_sha(&env, &remote), expected);

    // 切兩次：失敗，原檔不變；再做一次接著傳。
    inside(&env, "echo original > cut/cut.bin");
    *proxy.cuts.lock().unwrap() = vec![30 * MB, 10 * MB];
    let up = client.upload(&[&source], &folder);
    assert!(!up.all_done() && up.resumable, "{up:?}");
    assert_eq!(inside(&env, "cat cut/cut.bin"), "original");
    let part: u64 = inside(&env, "stat -c %s cut/cut.bin.*.fmpart")
        .parse()
        .unwrap();
    assert!(part > 10 * MB && part < size, "{part}");
    proxy.cuts.lock().unwrap().clear();
    let up = client.upload(&[&source], &folder);
    assert!(up.all_done(), "{up:?}");
    assert_eq!(remote_sha(&env, &remote), expected);
    println!("上傳續傳：半檔 {} MB，第二次只花 {:?}", part / MB, up.took);

    // 下載。
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    client.list(Some(&folder)).unwrap();
    let item = client.target(&folder, "cut.bin");
    let work = Work::Download {
        items: vec![item],
        into: out.clone(),
    };
    *proxy.cuts.lock().unwrap() = vec![30 * MB, 10 * MB];
    let down = client.work(work.clone(), Decision::Skip);
    assert!(!down.all_done() && down.resumable, "{down:?}");
    assert!(!out.join("cut.bin").exists());
    let part = std::fs::metadata(local_part(&out, "cut.bin"))
        .unwrap()
        .len();
    assert!(part > 10 * MB && part < size, "{part}");
    proxy.cuts.lock().unwrap().clear();
    let down = client.work(work, Decision::Skip);
    assert!(down.all_done(), "{down:?}");
    assert_eq!(sha(&out.join("cut.bin")), expected);
    println!(
        "下載續傳：半檔 {} MB，第二次只花 {:?}",
        part / MB,
        down.took
    );
    assert!(
        down.items
            .iter()
            .all(|i| matches!(i.state, ItemState::Done { .. }))
    );
    client.shut_down();
    inside(&env, "rm -rf cut");
    std::fs::remove_dir_all(local).unwrap();
}

/// 一邊無聲中斷後，要在合理時間內回白話錯誤。
fn told(took: Duration, message: &str) {
    println!("{:.0} 秒後回報：{message}", took.as_secs_f64());
    assert!(
        (Duration::from_secs(30)..=Duration::from_secs(120)).contains(&took),
        "{took:?}"
    );
    assert!(
        ["中斷", "沒有回應", "連不上"]
            .iter()
            .any(|word| message.contains(word)),
        "{message}"
    );
}

fn failure(done: &Finished) -> String {
    done.items
        .iter()
        .find_map(|i| match &i.state {
            ItemState::Failed { message, .. } => Some(message.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{done:?}"))
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器；約 5 分鐘"]
fn a_silent_outage_is_noticed_and_can_be_continued() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "silent");
    let local = temp("silent");
    let source = local.join("silent.bin");
    let size = 64 * MB;
    let expected = make_file(&source, size, 11);
    let remote = format!("{folder}/silent.bin");
    let proxy = Proxy::new(PLAIN);
    let mut client = env.client(proxy.port);
    client.list(Some(&folder)).unwrap();

    // 上傳。
    *proxy.silence.after.lock().unwrap() = Some(20 * MB);
    let up = client.upload(&[&source], &folder);
    told(proxy.silence.since().elapsed(), &failure(&up));
    assert!(up.resumable);
    proxy.silence.end();
    let part: u64 = inside(&env, "stat -c %s silent/silent.bin.*.fmpart")
        .parse()
        .unwrap();
    assert!(part > 0 && part < size, "{part}");
    let up = client.upload(&[&source], &folder);
    assert!(up.all_done(), "{up:?}");
    assert_eq!(remote_sha(&env, &remote), expected);

    // 下載。
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    let item = client.target(&folder, "silent.bin");
    let work = Work::Download {
        items: vec![item],
        into: out.clone(),
    };
    *proxy.silence.after.lock().unwrap() = Some(20 * MB);
    let down = client.work(work.clone(), Decision::Skip);
    told(proxy.silence.since().elapsed(), &failure(&down));
    assert!(down.resumable);
    proxy.silence.end();
    let part = std::fs::metadata(local_part(&out, "silent.bin"))
        .unwrap()
        .len();
    assert!(part > 0 && part < size, "{part}");
    let down = client.work(work, Decision::Skip);
    assert!(down.all_done(), "{down:?}");
    assert_eq!(sha(&out.join("silent.bin")), expected);

    // 列目錄。
    client.list(Some(&folder)).unwrap();
    proxy.silence.begin();
    let (_, message) = client.list(Some(&folder)).unwrap_err();
    told(proxy.silence.since().elapsed(), &message);
    proxy.silence.end();
    assert!(!client.list(Some(&folder)).unwrap().is_empty());

    client.shut_down();
    inside(&env, "rm -rf silent");
    std::fs::remove_dir_all(local).unwrap();
}

/// 持續每秒 5 KB：一個大檔加八個小檔同時傳，上傳下載都不可以被判成斷線。
#[test]
#[ignore = "需要 tests/docker/up.sh 的容器，約 13 分鐘"]
fn five_kilobytes_per_second_is_not_an_error() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "five");
    let local = temp("five");
    let tree = local.join("tree");
    std::fs::create_dir(&tree).unwrap();
    let mut files = vec![(
        "big".to_owned(),
        make_file(&tree.join("big"), MB + 100_000, 1),
    )];
    for i in 0..8u64 {
        let name = format!("s{i}");
        let hash = make_file(&tree.join(&name), 100_000, 10 + i);
        files.push((name, hash));
    }
    let proxy = Proxy::new(PLAIN);
    let mut client = env.client(proxy.port);
    client.list(Some(&folder)).unwrap();
    proxy.rate.store(5 * 1024, Ordering::SeqCst);
    let up = client.upload(&[&tree], &folder);
    assert!(up.all_done(), "{up:?}");
    for (name, hash) in &files {
        assert_eq!(&remote_sha(&env, &format!("{folder}/tree/{name}")), hash);
    }
    let out = local.join("out");
    std::fs::create_dir(&out).unwrap();
    let down = client.download(&folder, "tree", &out);
    assert!(down.all_done(), "{down:?}");
    for (name, hash) in &files {
        assert_eq!(&sha(&out.join("tree").join(name)), hash);
    }
    println!("每秒 5 KB：上傳 {:?}、下載 {:?}", up.took, down.took);
}

/// 上傳，回注意事項與結果。
fn upload_noting(
    client: &mut Client,
    item: &Path,
    into: &str,
    decision: Decision,
) -> (Vec<String>, Finished) {
    let id = client.id();
    client.servers.send(Command::Prepare {
        id,
        site: client.site.id.clone(),
        work: Work::Upload {
            items: vec![item.to_path_buf()],
            into: RemotePath::parse(into).unwrap(),
        },
        by_ai: false,
        grant: Vec::new(),
        exact: Vec::new(),
    });
    let (warnings, clashes) = loop {
        match client.next() {
            Event::Prepared {
                id: i,
                warnings,
                clashes,
                ..
            } if i == id => break (warnings, clashes.len()),
            Event::Failed { id: i, message, .. } if i == id => panic!("{message}"),
            _ => {}
        }
    };
    let started = Instant::now();
    client.start(id, decision, clashes);
    (warnings, client.finish(id, started))
}

fn parts(env: &Env, folder: &str) -> String {
    inside(env, &format!("find {folder} -name '*.fmpart' | wc -l"))
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn a_server_that_cannot_rename_or_delete() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "norename");
    let local = temp("norename");
    let small = local.join("small.bin");
    let big = local.join("big.bin");
    let tree = local.join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    let small_sha = make_file(&small, 4096, 21);
    let big_sha = make_file(&big, 5 * MB, 22);
    let one = make_file(&tree.join("one"), 1000, 23);
    let two = make_file(&tree.join("sub/two"), 2 * MB, 24);

    let mut client = env.client(NO_RENAME);
    client.list(Some(&folder)).unwrap();
    // 自己試出來：直接上傳，但 SFTP 不寫回設定。
    for item in [&small, &big, &tree] {
        let done = client.upload(&[item], &folder);
        assert!(done.all_done(), "{done:?}");
    }
    assert!(!client.site.direct);
    assert_eq!(client.no_rename, 0);
    for (name, sha) in [
        ("small.bin", &small_sha),
        ("big.bin", &big_sha),
        ("tree/one", &one),
        ("tree/sub/two", &two),
    ] {
        assert_eq!(&remote_sha(&env, &format!("{folder}/{name}")), sha);
    }
    assert_eq!(parts(&env, "norename"), "0");
    // 不留下試探用的東西。
    assert_eq!(inside(&env, "find norename -name 'fmprobe*' | wc -l"), "0");
    // 修改時間照舊設定。
    let written = std::fs::metadata(&small).unwrap().modified().unwrap();
    let written = written.duration_since(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(
        inside(&env, "stat -c %Y norename/small.bin"),
        written.as_secs().to_string()
    );
    client.shut_down();

    // 第二次連線：再試一次（一個來回）。
    let mut again = env.client(NO_RENAME);
    again.list(Some(&folder)).unwrap();
    // 同名：略過就不動；取代會先講清楚，直接蓋掉。
    let new_sha = make_file(&small, 2000, 25);
    let (warnings, done) = upload_noting(&mut again, &small, &folder, Decision::Skip);
    assert!(
        warnings.iter().any(|w| w.contains("取代時會直接蓋掉原檔")),
        "{warnings:?}"
    );
    assert_eq!(done.items[0].state, ItemState::Skipped);
    assert_eq!(remote_sha(&env, &format!("{folder}/small.bin")), small_sha);
    let (_, done) = upload_noting(&mut again, &small, &folder, Decision::Replace);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(remote_sha(&env, &format!("{folder}/small.bin")), new_sha);
    assert!(!again.site.direct);
    assert_eq!(parts(&env, "norename"), "0");
    again.shut_down();
    inside(&env, "rm -rf norename");
    std::fs::remove_dir_all(local).unwrap();
}

#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn an_interrupted_direct_upload_is_said_or_cleared() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "directcut");
    let local = temp("directcut");
    let source = local.join("cut.bin");
    let size = 64 * MB;
    let expected = make_file(&source, size, 31);
    let remote = format!("{folder}/cut.bin");
    let left = format!("伺服器上留下不完整的檔案：{remote}");

    // 刪不掉的伺服器：斷線、取消都要講出留下哪一個。
    let proxy = Proxy::new(NO_RENAME);
    let mut client = env.client(proxy.port);
    client.list(Some(&folder)).unwrap();
    *proxy.cuts.lock().unwrap() = vec![20 * MB];
    let done = client.upload(&[&source], &folder);
    let message = failure(&done);
    assert!(message.contains(&left), "{message}");
    let have: u64 = inside(&env, "stat -c %s directcut/cut.bin")
        .parse()
        .unwrap();
    assert!(have > 0 && have < size, "{have}");
    proxy.cuts.lock().unwrap().clear();

    inside(&env, "rm directcut/cut.bin");
    client.list(Some(&folder)).unwrap();
    proxy.rate.store(2 * MB, Ordering::SeqCst);
    let (id, _, clashes) = client.prepare(Work::Upload {
        items: vec![source.clone()],
        into: RemotePath::parse(&folder).unwrap(),
    });
    client.start(id, Decision::Skip, clashes);
    loop {
        if let Event::Progress { progress, .. } = client.next()
            && progress.bytes_done > 4 * MB
        {
            break;
        }
    }
    let cancelled = Instant::now();
    client.servers.send(Command::Cancel { id });
    let done = client.finish(id, cancelled);
    assert!(done.cancelled, "{done:?}");
    let message = failure(&done);
    assert!(message.contains(&left), "{message}");
    proxy.rate.store(0, Ordering::SeqCst);

    // 取代途中斷線（刪不掉）：講出原檔現在不完整。
    inside(
        &env,
        "rm directcut/cut.bin && echo original > directcut/cut.bin",
    );
    client.list(Some(&folder)).unwrap();
    *proxy.cuts.lock().unwrap() = vec![20 * MB];
    let (_, done) = upload_noting(&mut client, &source, &folder, Decision::Replace);
    let message = failure(&done);
    assert!(message.contains(&left), "{message}");
    assert!(
        message.contains(&format!("原檔已經不在：{remote}")),
        "{message}"
    );
    assert!(!done.resumable);
    proxy.cuts.lock().unwrap().clear();
    client.shut_down();
    inside(&env, "rm directcut/cut.bin");

    // 刪得掉的伺服器（自己勾了直接上傳）：清掉、重連再傳一次。
    let proxy = Proxy::new(PLAIN);
    let mut client = env.client(proxy.port);
    client.site.direct = true;
    client.servers.send(Command::Site {
        site: Box::new(client.site.clone()),
    });
    client.list(Some(&folder)).unwrap();
    *proxy.cuts.lock().unwrap() = vec![20 * MB];
    let done = client.upload(&[&source], &folder);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(remote_sha(&env, &remote), expected);
    // 取代途中斷線（刪得掉）：講出原檔已經沒了。
    *proxy.cuts.lock().unwrap() = vec![20 * MB];
    let (_, done) = upload_noting(&mut client, &source, &folder, Decision::Replace);
    let message = failure(&done);
    assert!(
        message.contains(&format!("原檔已經不在：{remote}")),
        "{message}"
    );
    assert_eq!(inside(&env, "find directcut -type f | wc -l"), "0");
    proxy.cuts.lock().unwrap().clear();
    client.list(Some(&folder)).unwrap();
    let done = client.upload(&[&source], &folder);
    assert!(done.all_done(), "{done:?}");
    // 切兩次：失敗，寫到一半的刪掉了。
    inside(&env, "rm directcut/cut.bin");
    *proxy.cuts.lock().unwrap() = vec![30 * MB, 10 * MB];
    let done = client.upload(&[&source], &folder);
    failure(&done);
    assert!(done.resumable && done.from_start, "{done:?}");
    proxy.cuts.lock().unwrap().clear();
    assert_eq!(inside(&env, "find directcut -type f | wc -l"), "0");
    client.shut_down();
    inside(&env, "rm -rf directcut");
    std::fs::remove_dir_all(local).unwrap();
}

/// 只靠資料夾權限擋的情況：判斷結果要跟實際能不能改名一致。
#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn folder_permissions_do_not_look_like_a_server_that_cannot_rename() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "perm");
    // sticky：別人的檔不能動，自己的可以改名。`ro`：完全寫不進去。
    root(&format!(
        "mkdir {folder}/sticky {folder}/ro && chmod 1777 {folder}/sticky \
         && echo theirs > {folder}/sticky/theirs && chown root {folder}/sticky \
         && chown root {folder}/ro && chmod 755 {folder}/ro"
    ));
    let local = temp("perm");
    let mine = local.join("mine");
    let theirs = local.join("theirs");
    let sha = make_file(&mine, 3000, 41);
    make_file(&theirs, 3000, 42);

    let mut client = env.client(PLAIN);
    client.list(Some(&folder)).unwrap();
    let done = client.upload(&[&mine], &format!("{folder}/sticky"));
    assert!(done.all_done(), "{done:?}");
    assert_eq!(remote_sha(&env, &format!("{folder}/sticky/mine")), sha);
    let done = client.upload(&[&theirs], &format!("{folder}/sticky"));
    failure(&done);
    assert_eq!(inside(&env, "cat perm/sticky/theirs"), "theirs");
    failure(&client.upload(&[&mine], &format!("{folder}/ro")));
    assert!(!client.site.direct);
    client.shut_down();

    // 不能改名的伺服器上寫不進去的資料夾：只是失敗，不記成「不能改名」。
    let mut client = env.client(NO_RENAME);
    client.list(Some(&folder)).unwrap();
    failure(&client.upload(&[&mine], &format!("{folder}/ro")));
    assert!(!client.site.direct);
    assert_eq!(client.no_rename, 0);
    client.shut_down();
    root(&format!("rm -rf {folder}"));
    std::fs::remove_dir_all(local).unwrap();
}

/// sticky 資料夾裡 root 的檔：試改名過得了，一步取代才被拒。暫存檔要清掉、
/// 請使用者再傳一次，第二次警告後直接寫。
#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn a_replace_the_server_refuses_leaves_no_temporary_file() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "refused");
    root(&format!(
        "echo theirs > {folder}/a && chmod 666 {folder}/a && chown root {folder} && chmod 1777 {folder}"
    ));
    let local = temp("refused");
    let source = local.join("a");
    let sha = make_file(&source, 3000, 51);

    let mut client = env.client(PLAIN);
    client.list(Some(&folder)).unwrap();
    let (warnings, done) = upload_noting(&mut client, &source, &folder, Decision::Replace);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        failure(&done),
        "伺服器不准用改名取代這個檔案，原檔沒有動；要直接蓋掉原檔請再上傳一次。"
    );
    assert_eq!(inside(&env, "cat refused/a"), "theirs");
    assert_eq!(parts(&env, "refused"), "0");
    // 同一個資料夾的新檔照舊用暫存名稱、改得了名。
    let other = local.join("b");
    make_file(&other, 2000, 52);
    let (warnings, done) = upload_noting(&mut client, &other, &folder, Decision::Skip);
    assert!(
        warnings.is_empty() && done.all_done(),
        "{warnings:?} {done:?}"
    );
    let (warnings, done) = upload_noting(&mut client, &source, &folder, Decision::Replace);
    assert!(
        warnings.iter().any(|w| w.contains("取代時會直接蓋掉原檔")),
        "{warnings:?}"
    );
    assert!(done.all_done(), "{done:?}");
    assert_eq!(remote_sha(&env, &format!("{folder}/a")), sha);
    assert!(!client.site.direct);
    client.shut_down();
    root(&format!("rm -rf {folder}"));
    std::fs::remove_dir_all(local).unwrap();
}

/// 檢查完伺服器離線：沒傳的是失敗，不是完成。
#[test]
#[ignore = "需要 tests/docker/up.sh 的容器"]
fn nothing_counts_as_done_when_the_server_goes_offline() {
    fake_home();
    let env = Env::load();
    let folder = fresh(&env, "offline");
    let local = temp("offline");
    let one = local.join("one");
    let two = local.join("two");
    make_file(&one, 1000, 61);
    make_file(&two, 1000, 62);

    let proxy = Proxy::new(PLAIN);
    let mut client = env.client(proxy.port);
    client.list(Some(&folder)).unwrap();
    let (id, _, clashes) = client.prepare(Work::Upload {
        items: vec![one, two],
        into: RemotePath::parse(&folder).unwrap(),
    });
    proxy.go_offline();
    let started = Instant::now();
    client.start(id, Decision::Skip, clashes);
    let done = client.finish(id, started);
    assert_eq!(done.items.len(), 2);
    assert!(
        done.items
            .iter()
            .all(|i| matches!(i.state, ItemState::Failed { .. })),
        "{done:?}"
    );
    assert_eq!(inside(&env, "find offline -type f | wc -l"), "0");
    client.shut_down();
    inside(&env, "rm -rf offline");
    std::fs::remove_dir_all(local).unwrap();
}

/// 取代掉的檔保留原本的權限（例如網站的腳本）；新檔照伺服器預設。
#[test]
#[ignore = "需要容器"]
fn replacing_keeps_the_permissions_of_the_original() {
    let env = Env::load();
    inside(
        &env,
        "rm -rf modes && mkdir modes && cd modes && echo old > run.sh && echo old > secret \
         && chmod 755 run.sh && chmod 600 secret",
    );
    let local = temp("sftp-modes");
    let files: Vec<PathBuf> = ["run.sh", "secret", "new.sh"]
        .iter()
        .map(|name| {
            let file = local.join(name);
            std::fs::write(&file, "new content").unwrap();
            file
        })
        .collect();
    let folder = format!("{}/modes", env.home());
    let mut client = env.client(PLAIN);
    client.list(Some(&folder)).unwrap();
    let work = Work::Upload {
        items: files,
        into: RemotePath::parse(&folder).unwrap(),
    };
    let done = client.work(work, Decision::Replace);
    assert!(done.all_done(), "{done:?}");
    assert_eq!(
        inside(&env, "cd modes && stat -c '%a %s %n' run.sh secret"),
        "755 11 run.sh\n600 11 secret"
    );
    // 新檔的權限看伺服器的 umask（022 或 002）。
    let fresh = inside(&env, "stat -c %a modes/new.sh");
    assert!(["644", "664"].contains(&fresh.as_str()), "{fresh}");
    client.shut_down();
    inside(&env, "rm -rf modes");
    std::fs::remove_dir_all(local).unwrap();
}
