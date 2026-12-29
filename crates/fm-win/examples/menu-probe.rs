//! 探查與量測用：列出這台電腦上某個選取的「其他項目」（只讀，不執行任何一項）。
//! `menu-probe [--ours] [--shift] [--wait] [--worker fm.exe] [--folder 資料夾] 項目…`
//! `--wait`：列完停 5 秒（量工作行程的記憶體用）；`--worker`：換成別的 exe 當工作行程。
//! 同一個 exe 帶 `--shell-menu-worker` 就是工作行程。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fm_core::shell_menu::{MenuQuery, ShellItem, ShellMenu};

fn print(items: &[ShellItem], depth: usize) {
    for item in items {
        let pad = "  ".repeat(depth);
        if item.separator {
            println!("{pad}---");
            continue;
        }
        println!(
            "{pad}{:?} verb={:?} id={} icon={} drawn={} enabled={} checked={}",
            item.text,
            item.verb,
            item.id,
            item.icon.is_some(),
            item.drawn.is_some(),
            item.enabled,
            item.checked,
        );
        if let Some(children) = &item.children {
            print(children, depth + 1);
        }
    }
}

fn main() {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        .first()
        .is_some_and(|a| a == fm_win::SHELL_MENU_WORKER_ARG)
    {
        std::process::exit(fm_win::run_shell_menu_worker());
    }
    let mut flag = |name: &str| {
        let found = args.iter().position(|a| a == name);
        found.map(|at| args.remove(at)).is_some()
    };
    let (ours, extended, wait) = (flag("--ours"), flag("--shift"), flag("--wait"));
    let worker = args.iter().position(|a| a == "--worker").map(|at| {
        args.remove(at);
        PathBuf::from(args.remove(at))
    });
    let folder = args.iter().position(|a| a == "--folder").map(|at| {
        args.remove(at);
        PathBuf::from(args.remove(at))
    });
    let items: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();
    let folder = folder.or_else(|| items.first().and_then(|p| p.parent()).map(Into::into));
    let menu = fm_win::WindowsShellMenu::with(worker, Duration::from_secs(30), ours);
    for round in ["第一次", "沿用"] {
        let started = Instant::now();
        let answer = menu
            .query(MenuQuery {
                folder: folder.clone(),
                items: items.clone(),
                extended,
            })
            .recv_blocking();
        println!("{round}：{:?}", started.elapsed());
        match answer {
            Ok(Ok(entries)) if round == "第一次" => {
                print(&entries.items, 0);
                println!("讀不出來的：{}", entries.unreadable);
            }
            Ok(Ok(_)) => {}
            other => println!("{other:?}"),
        }
    }
    if wait {
        std::thread::sleep(Duration::from_secs(5));
    }
}
