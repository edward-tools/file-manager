//! 壓縮與解壓的邊界情況。

mod archive_support;
mod ops_support;

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use archive_support::*;
use fm_core::archive::{
    Archives, Extract, ExtractMode, Listing, NameEncoding, Need, PackFormat, Secret,
};
use fm_core::ops::{Choice, FileOps, ItemResult, OpEvent, Outcome, Request};
use fm_win::WindowsArchives;
use ops_support::*;

fn list(archive: &Path, passwords: Vec<Secret>) -> Listing {
    WindowsArchives::with_worker(worker())
        .list(archive, passwords, NameEncoding::Auto, false)
        .recv_blocking()
        .unwrap()
        .unwrap()
}

fn extract_here(archive: &Path, into: &Path) -> Extract {
    let mut request = Extract::new(archive, into);
    request.mode = ExtractMode::Here;
    request
}

fn messages(outcome: &Outcome) -> String {
    outcome
        .items
        .iter()
        .filter_map(|i| match &i.result {
            ItemResult::Failed(e) => Some(format!("{}: {}", i.source.display(), e.message)),
            _ => None,
        })
        .chain(outcome.notes.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn browsing_rejects_a_wrong_zip_password() {
    let sandbox = sandbox("browse-wrong-zip-password");
    let archive = sandbox.dir.join("locked.zip");
    let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
    zip.start_file(
        "a.txt",
        zip::write::SimpleFileOptions::default()
            .with_aes_encryption(zip::AesMode::Aes256, "correct"),
    )
    .unwrap();
    zip.write_all(b"encrypted").unwrap();
    zip.finish().unwrap();
    assert_eq!(
        list(&archive, vec![Secret::new("wrong")]).need,
        Some(Need::Password { wrong: true })
    );
    assert_eq!(list(&archive, vec![Secret::new("correct")]).need, None);

    let into = sandbox.folder("out");
    let plan = sandbox.prepare(Request::Extract(extract_here(&archive, &into)));
    assert_eq!(plan.need, Some(Need::Password { wrong: false }));
    let Request::Extract(mut retry) = plan.request else {
        panic!("不是解壓要求");
    };
    retry.passwords.push(Secret::new("correct"));
    fs::rename(&archive, sandbox.dir.join("old.zip")).unwrap();
    zip_with(&archive, &[("a.txt", b"replacement")]);
    let stale = sandbox
        .ops
        .prepare(Request::Extract(retry))
        .recv_blocking()
        .unwrap()
        .unwrap_err();
    assert_eq!(stale.message, fm_core::archive::archive_changed());
}

#[test]
fn extraction_rejects_edits_after_browsing_and_replacements_after_preparing() {
    let sandbox = sandbox("archive-replaced");
    let archive = sandbox.dir.join("source.zip");
    let into = sandbox.folder("out");
    zip_with(&archive, &[("a", b"1")]);
    let viewed = list(&archive, Vec::new());
    let mut request = extract_here(&archive, &into);
    request.stamp = viewed.stamp;
    request.entries = Some(vec![0]);
    let before = fs::metadata(&archive).unwrap();
    File::options()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_modified(before.modified().unwrap() - Duration::from_secs(2))
        .unwrap();
    let stale = sandbox
        .ops
        .prepare(Request::Extract(request))
        .recv_blocking()
        .unwrap()
        .unwrap_err();
    assert_eq!(stale.message, fm_core::archive::archive_changed());

    let plan = sandbox.prepare(Request::Extract(extract_here(&archive, &into)));
    let replacement = sandbox.dir.join("replacement.zip");
    fs::copy(&archive, &replacement).unwrap();
    let modified = fs::metadata(&archive).unwrap().modified().unwrap();
    File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    fs::rename(&archive, sandbox.dir.join("original.zip")).unwrap();
    fs::rename(&replacement, &archive).unwrap();
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert!(messages(&outcome).contains(fm_core::archive::archive_changed()));
    assert_eq!(fs::read_dir(into).unwrap().count(), 0);
}

fn running(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

// ---- 1. 7z 取消 ----

#[test]
fn cancelling_a_big_7z_stops_at_once_and_leaves_nothing() {
    let sandbox = sandbox("r1");
    let source = sandbox.folder("src");
    put(&source.join("big.bin"), &noise(200 << 20));
    let made = sandbox.folder("made");
    let pids = sandbox.ops.watch_archive_workers();
    let plan = sandbox.prepare(Request::Compress(fm_core::archive::Compress {
        items: targets(&[&source]),
        into: made.clone(),
        name: "x.7z".into(),
        format: PackFormat::SevenZ,
        level: fm_core::archive::Level::Normal,
        password: None,
        replace: false,
    }));
    let job = sandbox.ops.start(plan, Vec::new());
    let pid = pids.recv().unwrap();
    // 單一大檔也要看得到進度：壓完之前就有。
    let started = Instant::now();
    let seen = loop {
        match job.events.recv_blocking().unwrap() {
            OpEvent::Progress(p) if p.bytes_done > 0 && p.bytes_done < p.bytes_total => {
                break p.bytes_done;
            }
            OpEvent::Finished(outcome) => panic!("沒看到進度就結束了：{outcome:?}"),
            _ => {}
        }
        assert!(started.elapsed() < Duration::from_secs(30));
    };
    println!("看到進度 {seen}，{:?}", started.elapsed());
    let cancelled = Instant::now();
    job.cancel();
    let outcome = finish(job);
    let took = cancelled.elapsed();
    println!("取消花了 {took:?}");
    assert!(outcome.cancelled, "{outcome:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert!(
        !messages(&outcome).contains("意外結束"),
        "{}",
        messages(&outcome)
    );
    assert!(snapshot(&made).is_empty(), "{:?}", snapshot(&made).keys());
    assert!(!running(pid));
}

// ---- 2. ZIP 壓縮法 ----

const MAKE_ZIPS: &str = r#"
import sys, struct, zlib, zipfile
kind, out = sys.argv[1], sys.argv[2]
text = ('壓縮法測試 ' * 4000).encode('utf-8')

def manual(path, entries):
    # entries: (name bytes, flags, method, compressed, crc, size, extra)
    body, central = b'', b''
    for name, flags, method, data, crc, size, extra in entries:
        offset = len(body)
        body += struct.pack('<IHHHHHIIIHH', 0x04034b50, 20, flags, method, 0, 0x5821,
                            crc, len(data), size, len(name), len(extra)) + name + extra + data
        central += struct.pack('<IHHHHHHIIIHHHHHII', 0x02014b50, 20, 20, flags, method, 0, 0x5821,
                               crc, len(data), size, len(name), len(extra), 0, 0, 0, 0, offset) + name + extra
    end = struct.pack('<IHHHHIIH', 0x06054b50, 0, 0, len(entries), len(entries),
                      len(central), len(body), 0)
    open(path, 'wb').write(body + central + end)

if kind == 'lzma' or kind == 'bzip2':
    method = zipfile.ZIP_LZMA if kind == 'lzma' else zipfile.ZIP_BZIP2
    with zipfile.ZipFile(out, 'w', method) as z:
        z.writestr('x.txt', text)
elif kind == 'deflate64':
    # 只用 Huffman、不用重複參照的 deflate 資料流，同時也是合法的 Deflate64。
    c = zlib.compressobj(6, zlib.DEFLATED, -15, 9, zlib.Z_HUFFMAN_ONLY)
    data = c.compress(text) + c.flush()
    manual(out, [(b'x.txt', 0, 9, data, zlib.crc32(text), len(text), b'')])
elif kind == 'mixed':
    good = b'good'
    manual(out, [(b'good.txt', 0, 0, good, zlib.crc32(good), len(good), b''),
                 (b'odd.txt', 0, 97, b'????', zlib.crc32(good), len(good), b''),
                 (b'also.txt', 0, 0, good, zlib.crc32(good), len(good), b'')])
elif kind == 'dup':
    import warnings
    warnings.simplefilter('ignore')
    with zipfile.ZipFile(out, 'w') as z:
        z.writestr('same.txt', b'first')
        z.writestr('same.txt', b'second')
        z.writestr('other.txt', b'other')
elif kind in ('upath', 'upath_bad'):
    raw = '中文名稱.txt'.encode('big5')
    shown = '正確的名稱.txt'.encode('utf-8')
    crc = zlib.crc32(raw) ^ (1 if kind == 'upath_bad' else 0)
    payload = struct.pack('<BI', 1, crc) + shown
    extra = struct.pack('<HH', 0x7075, len(payload)) + payload
    manual(out, [(raw, 0, 0, b'x', zlib.crc32(b'x'), 1, extra)])
"#;

fn made(sandbox: &Sandbox, kind: &str) -> Option<PathBuf> {
    let path = sandbox.dir.join(format!("{kind}.zip"));
    python(MAKE_ZIPS, &[Path::new(kind), &path]).then_some(path)
}

#[test]
fn zip_compression_methods_explorer_can_meet() {
    let sandbox = sandbox("r2");
    let expected = "壓縮法測試 ".repeat(4000);
    let mut archives = Vec::new();
    for kind in ["lzma", "bzip2", "deflate64"] {
        let Some(path) = made(&sandbox, kind) else {
            return;
        };
        archives.push((kind, path));
    }
    let zstd = sandbox.dir.join("zstd.zip");
    let mut writer = zip::ZipWriter::new(File::create(&zstd).unwrap());
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Zstd);
    writer.start_file("x.txt", options).unwrap();
    writer.write_all(expected.as_bytes()).unwrap();
    writer.finish().unwrap();
    archives.push(("zstd", zstd));
    for (kind, archive) in archives {
        let target = sandbox.folder(&format!("out-{kind}"));
        let outcome = run(&sandbox, extract_here(&archive, &target));
        all_done(&outcome);
        assert_eq!(read(&target.join("x.txt")), expected, "{kind}");
    }
}

#[test]
fn one_unsupported_entry_does_not_stop_the_rest() {
    let sandbox = sandbox("r2-mixed");
    let Some(archive) = made(&sandbox, "mixed") else {
        return;
    };
    let listing = list(&archive, Vec::new());
    assert!(
        listing.entries[1]
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("這種壓縮法不支援")),
        "{listing:?}"
    );
    let target = sandbox.folder("out");
    let outcome = run(&sandbox, extract_here(&archive, &target));
    assert_eq!(read(&target.join("good.txt")), "good");
    assert_eq!(read(&target.join("also.txt")), "good");
    assert!(!exists(&target.join("odd.txt")));
    let text = messages(&outcome);
    assert!(
        text.contains("odd.txt") && text.contains("這種壓縮法不支援") && !text.contains("損壞"),
        "{text}"
    );
}

#[test]
fn identical_names_in_a_zip_are_reported() {
    let sandbox = sandbox("r7-dup");
    let Some(archive) = made(&sandbox, "dup") else {
        return;
    };
    let target = sandbox.folder("out");
    let outcome = run(&sandbox, extract_here(&archive, &target));
    assert_eq!(read(&target.join("same.txt")), "second");
    assert_eq!(read(&target.join("other.txt")), "other");
    let text = messages(&outcome);
    assert!(
        text.contains("same.txt") && text.contains("完全同名"),
        "{text}"
    );
}

#[test]
fn the_unicode_path_field_is_used_only_when_its_checksum_matches() {
    let sandbox = sandbox("r10");
    let Some(good) = made(&sandbox, "upath") else {
        return;
    };
    let bad = made(&sandbox, "upath_bad").unwrap();
    assert_eq!(list(&good, Vec::new()).entries[0].path, "正確的名稱.txt");
    let fallback = list(&bad, Vec::new());
    assert_eq!(fallback.entries[0].path, "中文名稱.txt", "{fallback:?}");
}

// ---- 3. 解壓合併 ----

#[test]
fn replacing_a_folder_merges_and_undo_puts_old_files_back() {
    let sandbox = sandbox("r3");
    let archive = sandbox.dir.join("x.zip");
    zip_with(
        &archive,
        &[
            ("f/same", b"new same"),
            ("f/added", b"added"),
            ("f/sub/deep", b"new deep"),
            ("f/sub/more", b"more"),
            ("f/fresh/a", b"a"),
            ("f/clash", b"file that meets a folder"),
        ],
    );
    let target = sandbox.folder("out");
    put(&target.join("f/same"), b"old same");
    put(&target.join("f/keep"), b"keep");
    put(&target.join("f/sub/deep"), b"old deep");
    put(&target.join("f/sub/keep2"), b"keep2");
    put(&target.join("f/clash/inside"), b"inside");
    let before = snapshot(&target);
    let (plan, outcome) = run_with(&sandbox, extract_here(&archive, &target), Choice::Replace);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].cannot_replace, None);
    assert_eq!(read(&target.join("f/same")), "new same");
    assert_eq!(read(&target.join("f/added")), "added");
    assert_eq!(read(&target.join("f/sub/deep")), "new deep");
    assert_eq!(read(&target.join("f/sub/more")), "more");
    assert_eq!(read(&target.join("f/fresh/a")), "a");
    // 不在壓縮檔裡的都還在。
    assert_eq!(read(&target.join("f/keep")), "keep");
    assert_eq!(read(&target.join("f/sub/keep2")), "keep2");
    // 檔案遇到同名資料夾：不能取代，另外取名。
    assert_eq!(read(&target.join("f/clash/inside")), "inside");
    assert_eq!(
        read(&target.join("f/clash (2)")),
        "file that meets a folder"
    );
    assert!(
        messages(&outcome).contains("clash"),
        "{}",
        messages(&outcome)
    );
    let binned = in_bin(&[&sandbox.dir]);
    assert!(
        binned
            .iter()
            .any(|(_, data, p)| p.ends_with("out\\f\\same")
                && fs::read(data).unwrap() == b"old same"),
        "{binned:?}"
    );
    assert!(!binned.iter().any(|(_, _, p)| p.ends_with("out\\f")));
    let (_, undone) = sandbox.undo(&outcome);
    all_done(&undone);
    assert!(
        snapshot(&target) == before,
        "{:?}",
        snapshot(&target).keys()
    );
}

// ---- 6. 上限與密碼 ----

#[test]
fn a_7z_of_empty_files_does_not_accept_a_wrong_password() {
    let sandbox = sandbox("r6-empty");
    let source = sandbox.folder("src/e");
    put(&source.join("a"), b"");
    put(&source.join("b"), b"");
    let made = sandbox.folder("made");
    all_done(&compress(
        &sandbox,
        &[&source],
        &made,
        "e.7z",
        PackFormat::SevenZ,
        Some("right"),
    ));
    let archive = made.join("e.7z");
    let target = sandbox.folder("out");
    let mut request = Extract::new(&archive, &target);
    request.passwords = vec![Secret::new("wrong")];
    let plan = sandbox.prepare(Request::Extract(request));
    assert_eq!(plan.need, Some(Need::Password { wrong: true }));
}

// ---- 9. UDF 連結、紀錄收尾 ----

#[test]
fn a_symbolic_link_inside_udf_is_not_created() {
    let sandbox = sandbox("r9-udf");
    let source = sandbox.folder("src");
    put(&source.join("plain.txt"), b"plain");
    put(&source.join("link.bin"), &[b'L'; 777]);
    let image = sandbox.dir.join("u.iso");
    iso(&source, &image, 4, 0x102);
    // 把那一個 File Entry 的類型改成符號連結（ECMA-167 的 ICB FileType 12）。
    let mut bytes = fs::read(&image).unwrap();
    let mut patched = 0;
    for at in (0..bytes.len() - 2048).step_by(2048) {
        let tag = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        if !matches!(tag, 261 | 266) || bytes[at + 16 + 11] != 5 {
            continue;
        }
        let size = u64::from_le_bytes(bytes[at + 56..at + 64].try_into().unwrap());
        if size == 777 {
            bytes[at + 16 + 11] = 12;
            // 描述子本體的 CRC（CCITT，起始 0）與標籤的檢查和。
            let length = usize::from(u16::from_le_bytes([bytes[at + 10], bytes[at + 11]]));
            let mut crc = 0u16;
            for &byte in &bytes[at + 16..at + 16 + length] {
                crc ^= u16::from(byte) << 8;
                for _ in 0..8 {
                    crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x1021 } else { 0 };
                }
            }
            bytes[at + 8..at + 10].copy_from_slice(&crc.to_le_bytes());
            let sum = (0..16)
                .filter(|&i| i != 4)
                .fold(0u8, |sum, i| sum.wrapping_add(bytes[at + i]));
            bytes[at + 4] = sum;
            patched += 1;
        }
    }
    assert_eq!(patched, 1);
    fs::write(&image, bytes).unwrap();
    let target = sandbox.folder("out");
    let outcome = run(&sandbox, extract_here(&image, &target));
    assert_eq!(read(&target.join("plain.txt")), "plain");
    assert!(!exists(&target.join("link.bin")), "{outcome:?}");
    assert!(
        messages(&outcome).contains("連結"),
        "{}",
        messages(&outcome)
    );
}

/// 紀錄裡開始的每一件都有結束。
fn journal_closed(sandbox: &Sandbox) {
    let mut begun = 0;
    let mut ended = 0;
    for file in fs::read_dir(sandbox.dir.join(".config").join("journal")).unwrap() {
        let content = fs::read_to_string(file.unwrap().path()).unwrap();
        begun += content.matches("\"kind\":\"begin\"").count();
        ended += content.matches("\"kind\":\"end\"").count();
    }
    assert_eq!(begun, ended);
    assert!(begun > 0);
}

#[test]
fn early_failures_still_close_the_journal() {
    let sandbox = sandbox("r9-journal");
    let archive = sandbox.dir.join("x.zip");
    zip_with(&archive, &[("a", b"1")]);
    let target = sandbox.folder("out");
    // 目的資料夾在開始前被換掉：建不了暫存資料夾。
    let plan = sandbox.prepare(Request::Extract(extract_here(&archive, &target)));
    fs::rename(&target, sandbox.dir.join("moved")).unwrap();
    fs::create_dir(&target).unwrap();
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert!(!messages(&outcome).is_empty());

    // 工作行程開不起來。
    sandbox.ops.set_archive_tools(Some(worker()), None, None);
    let plan = sandbox.prepare(Request::Extract(extract_here(&archive, &target)));
    sandbox
        .ops
        .set_archive_tools(Some(sandbox.dir.join("no-such.exe")), None, None);
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert!(!messages(&outcome).is_empty());
    assert!(
        !snapshot(&target)
            .keys()
            .any(|p| p.to_string_lossy().contains(".fm-"))
    );

    let made = sandbox.folder("made");
    let source = sandbox.file("s.txt", "s");
    let request = |name: &str| {
        Request::Compress(fm_core::archive::Compress {
            items: targets(&[&source]),
            into: made.clone(),
            name: name.into(),
            format: PackFormat::Zip,
            level: fm_core::archive::Level::Fast,
            password: None,
            replace: false,
        })
    };
    let plan = sandbox.prepare(request("a.zip"));
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert!(!messages(&outcome).is_empty());
    sandbox.ops.set_archive_tools(Some(worker()), None, None);
    let plan = sandbox.prepare(request("b.zip"));
    fs::remove_file(&source).unwrap();
    sandbox.file("s.txt", "replaced");
    let outcome = finish(sandbox.ops.start(plan, Vec::new()));
    assert!(!messages(&outcome).is_empty());
    journal_closed(&sandbox);
}

// ---- 4. 主程式不見 ----

const CHILD: &str = "FM_REVIEW_CHILD";

fn leftovers(folder: &Path) -> Vec<PathBuf> {
    snapshot(folder)
        .into_keys()
        .filter(|p| p.to_string_lossy().contains(".fm-"))
        .collect()
}

/// 只在被下面的測試當子行程叫起來時做事：開始壓縮與解壓之後直接消失。
#[test]
fn child_dies_mid_job() {
    let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let ops = fm_win::WindowsFileOps::new(dir.join(".config"));
    ops.set_archive_tools(Some(worker()), None, None);
    let pids = ops.watch_archive_workers();
    let plan = ops
        .prepare(Request::Compress(fm_core::archive::Compress {
            items: targets(&[&dir.join("src")]),
            into: dir.join("made"),
            name: "x.tar.gz".into(),
            format: PackFormat::TarGz,
            level: fm_core::archive::Level::Best,
            password: None,
            replace: false,
        }))
        .recv_blocking()
        .unwrap()
        .unwrap();
    let job = ops.start(plan, Vec::new());
    let pid = pids.recv().unwrap();
    while !matches!(
        job.events.recv_blocking().unwrap(),
        OpEvent::Progress(p) if p.bytes_done > 0
    ) {}
    fs::write(dir.join("pid"), pid.to_string()).unwrap();
    std::process::exit(7);
}

#[test]
fn when_the_main_process_dies_the_worker_dies_and_temps_are_cleared_next_time() {
    let sandbox = sandbox("r4");
    let source = sandbox.folder("src");
    put(&source.join("big.bin"), &noise(300 << 20));
    let made = sandbox.folder("made");
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["child_dies_mid_job", "--exact", "--test-threads=1"])
        .env(CHILD, &sandbox.dir)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(7));
    let pid: u32 = read(&sandbox.dir.join("pid")).parse().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!running(pid), "工作行程還在");
    let found = sandbox.ops.unfinished().recv_blocking().unwrap().unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(leftovers(&made).is_empty(), "{:?}", leftovers(&made));
}

// ---- 長路徑 ----

/// 超過 260 字元的深層資料夾。
fn deep(sandbox: &Sandbox, name: &str) -> PathBuf {
    let mut relative = name.to_string();
    for _ in 0..6 {
        relative.push('/');
        relative.push_str(&"很深的資料夾".repeat(8));
    }
    let path = sandbox.folder(&relative);
    assert!(path.as_os_str().len() > 300);
    path
}

#[test]
fn extracting_and_compressing_work_beyond_260_characters() {
    let sandbox = sandbox("long-path");
    let from = deep(&sandbox, "from");
    put(&from.join("資料/a.txt"), b"long path content");
    let out = deep(&sandbox, "out");
    let made = deep(&sandbox, "made");
    for (name, format) in [
        ("x.zip", PackFormat::Zip),
        ("x.7z", PackFormat::SevenZ),
        ("x.tar.gz", PackFormat::TarGz),
    ] {
        let outcome = compress(&sandbox, &[&from.join("資料")], &made, name, format, None);
        assert!(exists(&made.join(name)), "{name}: {}", messages(&outcome));
        let into = out.join(name.replace('.', "-"));
        fs::create_dir(verbatim(&into)).unwrap();
        let outcome = run(&sandbox, extract_here(&made.join(name), &into));
        assert!(
            exists(&into.join("資料/a.txt")),
            "{name}: {}",
            messages(&outcome)
        );
        assert_eq!(read(&into.join("資料/a.txt")), "long path content");
    }
    assert!(leftovers(&out).is_empty(), "{:?}", leftovers(&out));
    assert!(leftovers(&made).is_empty(), "{:?}", leftovers(&made));
}

// ---- 看內容不需要密碼 ----

#[test]
fn a_zip_with_readable_names_lists_without_a_password() {
    let sandbox = sandbox("list-locked-contents");
    let archive = sandbox.dir.join("locked.zip");
    let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
    zip.start_file(
        "a.txt",
        zip::write::SimpleFileOptions::default()
            .with_aes_encryption(zip::AesMode::Aes256, "correct"),
    )
    .unwrap();
    zip.write_all(b"encrypted").unwrap();
    zip.finish().unwrap();
    let listing = list(&archive, Vec::new());
    assert_eq!(listing.need, None);
    assert_eq!(listing.entries.len(), 1);
    assert!(listing.entries[0].encrypted);
}
