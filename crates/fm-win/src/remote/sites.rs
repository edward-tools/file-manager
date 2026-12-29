//! 遠端連線（SFTP／FTP）的幾件事。
//!
//! 這裡只檢查要求本身與本機路徑（白名單）；連線清單與傳輸在畫面那一側。
//! 連線清單、新增馬上回；其他是工作，二十秒內做完直接回結果，不然回工作編號。
//! 改名、刪除、搬移、覆蓋要使用者在視窗確認；管道上沒有任何方式代替使用者按。

#![allow(clippy::result_large_err)] // 錯誤就是要回給 AI 的那一則

use async_channel::Sender;
use fm_core::net::{Protocol, RemotePath};
use fm_core::remote::{AiWork, Answer, AppCall, NewSite, Refusal};

use super::answer::{NO_APP, Request, not_allowed, refuse};
use super::guard::Allowed;

const BAD_REMOTE: &str = "遠端路徑要用 / 開頭，而且不能有「..」。";

fn bad(message: impl Into<String>) -> Answer {
    refuse(Refusal::BadRequest, message)
}

fn remote_path(text: &str) -> Result<RemotePath, Answer> {
    RemotePath::parse(text).ok_or_else(|| bad(BAD_REMOTE))
}

fn protocol(text: Option<&str>) -> Result<Protocol, Answer> {
    match text.map(str::trim).unwrap_or_default() {
        "" | "auto" => Ok(Protocol::Auto),
        "sftp" => Ok(Protocol::Sftp),
        "ftps_explicit" => Ok(Protocol::FtpsExplicit),
        "ftps_implicit" => Ok(Protocol::FtpsImplicit),
        "ftp" => Ok(Protocol::Ftp),
        _ => Err(bad(
            "protocol 只能是 auto、sftp、ftps_explicit、ftps_implicit、ftp。",
        )),
    }
}

fn connection(text: &str) -> Result<String, Answer> {
    let text = text.trim();
    if text.is_empty() {
        return Err(bad("要給連線的名稱或 id；用 remote_sites 查。"));
    }
    Ok(text.to_owned())
}

/// 一次最多刪幾項。
const MOST_DELETE: usize = 100;

/// 根目錄以外的遠端路徑，至少一個。
fn items(paths: &[String]) -> Result<Vec<RemotePath>, Answer> {
    let mut found = Vec::new();
    for path in paths {
        let path = remote_path(path)?;
        if path.name().is_none() {
            return Err(bad("不能整個處理根目錄，請指定裡面的項目。"));
        }
        found.push(path);
    }
    if found.is_empty() {
        return Err(bad("沒有要處理的項目。"));
    }
    Ok(found)
}

/// `remote_add` 照要求寫的樣子。
pub(super) struct AddAsk<'a> {
    pub name: &'a str,
    pub host: &'a str,
    pub user: &'a str,
    pub port: Option<u32>,
    pub protocol: Option<&'a str>,
    pub key: Option<&'a str>,
    pub agent: bool,
    pub start: Option<&'a str>,
    pub direct: bool,
}

impl Request<'_> {
    /// 畫面馬上回的那兩件。
    fn ask_app(&self, call: impl FnOnce(Sender<Answer>) -> AppCall) -> Answer {
        if !self.shared.current(self.generation) {
            return not_allowed();
        }
        let (reply, result) = async_channel::bounded(1);
        if self.shared.calls.try_send(call(reply)).is_err() {
            return refuse(Refusal::Failed, NO_APP);
        }
        self.receive(&result)
            .unwrap_or_else(|| refuse(Refusal::Failed, NO_APP))
    }

    pub(super) fn remote_sites(&self) -> Answer {
        self.ask_app(AppCall::Sites)
    }

    pub(super) fn remote_add(&self, ask: &AddAsk) -> Answer {
        let protocol = match protocol(ask.protocol) {
            Ok(protocol) => protocol,
            Err(refused) => return refused,
        };
        let new = NewSite {
            name: ask.name.to_owned(),
            host: ask.host.to_owned(),
            user: ask.user.to_owned(),
            port: ask.port,
            protocol,
            key: ask.key.map(str::to_owned).filter(|k| !k.trim().is_empty()),
            agent: ask.agent,
            start: ask.start.map(str::to_owned),
            direct: ask.direct,
        };
        self.ask_app(|reply| AppCall::AddSite(Box::new(new), reply))
    }

    pub(super) fn remote_list(&self, to: &str, folder: Option<&str>, offset: u64) -> Answer {
        let prepared = connection(to).and_then(|to| {
            let folder = match folder.filter(|f| !f.is_empty()) {
                Some(folder) => Some(remote_path(folder)?),
                None => None,
            };
            Ok((to, folder))
        });
        let (to, folder) = match prepared {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        let title = format!("列出遠端資料夾（{to}）");
        match self.create("remote_list", title, Vec::new()) {
            Ok(job) => self.run(
                job,
                AiWork::RemoteList {
                    connection: to,
                    folder,
                    offset,
                },
            ),
            Err(refused) => refused,
        }
    }

    pub(super) fn remote_download(
        &self,
        allowed: &Allowed,
        to: &str,
        paths: &[String],
        into: &str,
    ) -> Answer {
        let to = match connection(to) {
            Ok(to) => to,
            Err(refused) => return refused,
        };
        let Some(into) = allowed.folder(into) else {
            return not_allowed();
        };
        let mut items = Vec::new();
        for path in paths {
            match remote_path(path) {
                Ok(path) if path.name().is_some() => items.push(path),
                Ok(_) => return bad("不能整個下載根目錄，請指定裡面的項目。"),
                Err(refused) => return refused,
            }
        }
        if items.is_empty() {
            return bad("沒有要下載的項目。");
        }
        let title = format!("從遠端下載（{to}）");
        match self.create("remote_download", title, vec![into.clone()]) {
            Ok(job) => self.run(
                job,
                AiWork::RemoteDownload {
                    connection: to,
                    paths: items,
                    into,
                },
            ),
            Err(refused) => refused,
        }
    }

    pub(super) fn remote_upload(
        &self,
        allowed: &Allowed,
        to: &str,
        sources: &[String],
        into: &str,
        replace: bool,
    ) -> Answer {
        let to = match connection(to) {
            Ok(to) => to,
            Err(refused) => return refused,
        };
        // 有一個不在範圍內就整件不做。
        let mut items = Vec::new();
        for source in sources {
            let Some(real) = allowed.check(source) else {
                return not_allowed();
            };
            items.push(real.path);
        }
        if items.is_empty() {
            return bad("沒有要上傳的項目。");
        }
        let into = match remote_path(into) {
            Ok(into) => into,
            Err(refused) => return refused,
        };
        let title = format!("上傳到遠端（{to}）");
        match self.create("remote_upload", title, items.clone()) {
            Ok(job) => self.run(
                job,
                AiWork::RemoteUpload {
                    connection: to,
                    sources: items,
                    into,
                    replace,
                },
            ),
            Err(refused) => refused,
        }
    }

    pub(super) fn remote_rename(&self, to: &str, path: &str, name: &str) -> Answer {
        let prepared = connection(to).and_then(|to| {
            let path = remote_path(path)?;
            if path.name().is_none() {
                return Err(bad("根目錄不能改名。"));
            }
            if RemotePath::root().join(name).is_none() {
                return Err(bad("新名稱不能是空白、「.」「..」，也不能有「/」。"));
            }
            Ok((to, path))
        });
        let (to, path) = match prepared {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        let work = AiWork::RemoteRename {
            connection: to.clone(),
            path,
            name: name.to_owned(),
        };
        self.change("remote_rename", format!("遠端改名（{to}）"), work)
    }

    pub(super) fn remote_delete(&self, to: &str, paths: &[String]) -> Answer {
        if paths.len() > MOST_DELETE {
            return bad(format!("一次最多刪 {MOST_DELETE} 項，請分次。"));
        }
        let prepared = connection(to).and_then(|to| Ok((to, items(paths)?)));
        let (to, paths) = match prepared {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        let work = AiWork::RemoteDelete {
            connection: to.clone(),
            paths,
        };
        self.change("remote_delete", format!("遠端刪除（{to}）"), work)
    }

    pub(super) fn remote_move(
        &self,
        to: &str,
        paths: &[String],
        into: &str,
        replace: bool,
    ) -> Answer {
        let prepared = connection(to).and_then(|to| Ok((to, items(paths)?, remote_path(into)?)));
        let (to, paths, into) = match prepared {
            Ok(found) => found,
            Err(refused) => return refused,
        };
        let work = AiWork::RemoteMove {
            connection: to.clone(),
            paths,
            into,
            replace,
        };
        self.change("remote_move", format!("遠端搬移（{to}）"), work)
    }

    /// 只動伺服器的工作：沒有本機路徑。
    fn change(&self, tool: &'static str, title: String, work: AiWork) -> Answer {
        match self.create(tool, title, Vec::new()) {
            Ok(job) => self.run(job, work),
            Err(refused) => refused,
        }
    }
}
