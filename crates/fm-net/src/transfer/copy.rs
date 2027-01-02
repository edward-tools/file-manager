//! 同一台主機內複製一個檔。來源只讀；一律先寫目的端的暫時名稱，大小對得上才改成
//! 正式名稱。主機支援 `copy-data` 就由它自己抄，不然邊讀邊寫回去（本機不留暫存檔）。
//! 不能改名的主機那個檔算失敗，**不**沿用上傳「直接寫正式名稱」那條路。

use super::*;

/// `copy-data` 一段這麼大：每段之間更新進度、看暫停與取消。
const STEP: u64 = 8 << 20;
/// 取消時，主機正在抄的那一段最多再等這麼久。
const STEP_AFTER_CANCEL: Duration = Duration::from_secs(5);

/// 沒做成的原因，以及要清掉的暫時檔。
type Failed = (Problem, Option<RemotePath>);

/// 讀來源用哪一條線：FTP 另外有一條，SFTP 讀寫同一條。
fn side<'a>(
    other: &'a mut Option<&mut Box<dyn Session>>,
    session: &'a mut Box<dyn Session>,
) -> &'a mut Box<dyn Session> {
    match other {
        Some(other) => other,
        None => session,
    }
}

/// FTP：一次拿著寫的和讀的兩條線，一個檔一個檔做。暫停停在檔案之間。
pub(super) async fn pairs(job: &Arc<Job>, lane: &mut TransferLane) -> Result<()> {
    while !job.cancel.is_cancelled() && job.waiting() {
        if *job.paused.borrow() {
            lane.yield_session();
        }
        job.hold().await;
        let Some(file) = job.next(false) else {
            break;
        };
        let (Origin::Remote(source), Place::Remote(dest)) = (file.from.clone(), file.dest.clone())
        else {
            job.settle(
                file,
                Err((Fail::other(fm_core::t!(net::wrong_direction)).into(), 0)),
            );
            continue;
        };
        // 剛關掉的線伺服器可能還沒收掉：開第二條被拒時等幾百毫秒再試幾次。
        let mut again = 0;
        let opened = loop {
            match lane.pair(&job.shared).await.map(|_| ()) {
                Err(fail) if again < 5 && !fail.lost && fail.kind == FailKind::Other => {
                    again += 1;
                    // 空出來的那一條可能剛被瀏覽占走：閒著的收回來。
                    job.host.drop_idle_lines();
                    tokio::select! {
                        () = job.cancel.cancelled() => break Err(Fail::cancelled()),
                        () = tokio::time::sleep(Duration::from_millis(300)) => {}
                    }
                }
                // 其他的（含取消密碼視窗）照最後這一次的結果，不再開一次。
                other => break other,
            }
        };
        let both = match opened {
            Ok(()) => lane.pair(&job.shared).await,
            Err(fail) => Err(fail),
        };
        let (write, read) = match both {
            Ok(both) => both,
            Err(fail) => {
                job.queue(file, true);
                return Err(fail);
            }
        };
        *lock(&job.current) = file.from.shown();
        let mut sent = 0;
        let result = job
            .copy_one(write, Some(read), &file, &source, &dest, &mut sent)
            .await;
        let result = match result {
            Ok(()) => Ok(()),
            Err((problem, part)) => {
                // 傳到一半的控制連線要先關掉，只准少數連線的主機才開得出清理用的那一條。
                lane.discard();
                let problem = match part {
                    Some(part) => job.sweep(problem, &part).await,
                    None => problem,
                };
                Err((problem, sent))
            }
        };
        after(job, lane, file, result).await;
    }
    if job.cancel.is_cancelled() {
        lane.discard();
    }
    Ok(())
}

impl Job {
    /// 暫時檔清不掉：原本的結果後面寫出它在哪。
    fn with_left(problem: Problem, part: &RemotePath) -> Problem {
        let left = fm_core::t!(net::copy_temp_left(&part));
        match problem {
            Problem::Failed(fail) => Problem::left(Some(&fail), left),
            Problem::Uncertain(message) => Problem::Uncertain(format!("{message} {left}")),
            Problem::Left(first) => Problem::Left(Left {
                message: format!("{} {left}", first.message),
                brief: format!("{} {left}", first.brief),
                kind: first.kind,
            }),
        }
    }

    /// 用 `session` 清掉暫時檔；清不掉再另外開線試。
    pub(super) async fn cleared(
        &self,
        session: &mut Box<dyn Session>,
        problem: Problem,
        part: &RemotePath,
    ) -> Problem {
        if self.clear(session, part, true).await == Some(true) {
            problem
        } else {
            self.sweep(problem, part).await
        }
    }

    /// 手上沒有可用的線時清暫時檔。取消（含中斷連線）後不重新登入。
    async fn sweep(&self, problem: Problem, part: &RemotePath) -> Problem {
        // 剛關掉或斷掉的線，伺服器要一點時間才收掉。
        for again in 0..5 {
            if again > 0 {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            let reconnect = !self.cancel.is_cancelled();
            let opening = self.host.another(&self.shared, reconnect);
            match tokio::time::timeout(CLEAR_FIRST, opening).await {
                Ok(Ok(mut fresh)) => {
                    if self.clear(&mut fresh, part, true).await == Some(true) {
                        return problem;
                    }
                }
                Ok(Err(fail)) if fail.lost => break,
                _ => {}
            }
        }
        Self::with_left(problem, part)
    }

    pub(super) async fn copy_one(
        &self,
        session: &mut Box<dyn Session>,
        mut other: Option<&mut Box<dyn Session>>,
        file: &File,
        source: &RemotePath,
        dest: &RemotePath,
        sent: &mut u64,
    ) -> std::result::Result<(), Failed> {
        let cancel = &self.cancel;
        let plain = |fail: Fail| (Problem::from(fail), None);
        let there = cancellable(cancel, side(&mut other, session).stat(source))
            .await
            .map_err(plain)?
            .filter(|s| s.kind == RemoteKind::File)
            .ok_or_else(|| plain(Fail::other(fm_core::t!(net::server_source_gone))))?;
        // 問不到大小就是不知道：讀到檔尾為準，不拿 0 當大小。
        let known = there.size;
        let size = known.unwrap_or(file.size);
        let modified = match there.modified {
            Some(modified) => Some(modified),
            None => cancellable(cancel, side(&mut other, session).modified(source))
                .await
                .map_err(plain)?,
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let unique = format!("{source}|{now}");
        let name = self.part_name(&unique, size, modified, dest.as_str());
        let parent = dest
            .parent()
            .ok_or_else(|| plain(Fail::other(fm_core::t!(net::name_unusable))))?;
        let part = parent
            .join(&name)
            .ok_or_else(|| plain(Fail::other(fm_core::t!(net::name_unusable))))?;
        let _claim = self.claim(dest.as_str()).map_err(plain)?;

        let written = async {
            let copied = match known {
                Some(size) => {
                    self.server_side(session, source, &part, size, other.is_some(), sent)
                        .await?
                }
                None => false,
            };
            let size = if copied {
                size
            } else {
                self.relay(session, &mut other, source, &part, known, sent)
                    .await?
            };
            // 主機自己抄到檔尾就算成功，大小一定要自己核對。
            let quick = cancellable(cancel, session.confirm(&part)).await?;
            let arrived = match quick {
                Some(found) => Some(found),
                None => cancellable(cancel, session.stat(&part)).await?,
            };
            if arrived.and_then(|s| s.size) != Some(size) {
                return Err(Fail::other(fm_core::t!(net::copy_size_mismatch)));
            }
            let after = cancellable(cancel, side(&mut other, session).stat(source)).await?;
            if after.is_none_or(|a| {
                a.size != there.size || a.modified.zip(there.modified).is_some_and(|(a, b)| a != b)
            }) {
                return Err(Fail::other(fm_core::t!(net::copy_source_changed)));
            }
            // 權限與時間盡量照舊，設不成不算錯。
            cancellable(cancel, session.keep_mode(source, &part)).await?;
            if let Some(modified) = modified {
                cancellable(cancel, session.set_modified(&part, modified)).await?;
            }
            if file.replace.is_some() {
                // 暫時檔出現在來源旁邊＝兩邊其實是同一個資料夾（捷徑、大小寫）：絕不取代。
                let beside = source.parent().and_then(|p| p.join(&name));
                let same = source.parent().as_ref() == Some(&parent)
                    || match beside {
                        Some(beside) => cancellable(cancel, session.stat(&beside)).await?.is_some(),
                        None => false,
                    };
                if same {
                    return Err(Fail::other(fm_core::t!(net::copy_same_file)));
                }
            }
            if cancel.is_cancelled() {
                return Err(Fail::cancelled());
            }
            Ok(size)
        }
        .await;
        let size = match written {
            Ok(size) => size,
            Err(fail) => return Err((fail.into(), Some(part))),
        };
        self.settle_in(session, file, &part, dest, size).await
    }

    /// 主機自己抄。`false`＝沒有這個功能，什麼都沒留下。
    async fn server_side(
        &self,
        session: &mut Box<dyn Session>,
        source: &RemotePath,
        part: &RemotePath,
        size: u64,
        two_lines: bool,
        sent: &mut u64,
    ) -> Result<bool> {
        let cancel = &self.cancel;
        if two_lines {
            return Ok(false);
        }
        let Some(mut copier) = cancellable(cancel, session.server_copy(source, part)).await? else {
            return Ok(false);
        };
        let mut at = 0;
        while at < size {
            self.hold().await;
            if cancel.is_cancelled() {
                return Err(Fail::cancelled());
            }
            let length = STEP.min(size - at);
            let supported = {
                let mut step = copier.step(at, length);
                tokio::select! {
                    done = &mut step => done?,
                    () = cancel.cancelled() => {
                        let _ = tokio::time::timeout(STEP_AFTER_CANCEL, &mut step).await;
                        return Err(Fail::cancelled());
                    }
                }
            };
            if !supported {
                // 一段都還沒抄就說不支援：拿掉剛建的空檔，改走邊讀邊寫。
                drop(copier.finish().await);
                cancellable(cancel, session.remove_file(part)).await?;
                self.bytes.fetch_sub(*sent, Ordering::Relaxed);
                *sent = 0;
                return Ok(false);
            }
            at += length;
            self.count(sent, length);
        }
        cancellable(cancel, copier.finish()).await?;
        Ok(true)
    }

    /// 經過這台電腦：讀一塊寫一塊，只用固定大小的記憶體。
    async fn relay(
        &self,
        session: &mut Box<dyn Session>,
        other: &mut Option<&mut Box<dyn Session>>,
        source: &RemotePath,
        part: &RemotePath,
        size: Option<u64>,
        sent: &mut u64,
    ) -> Result<u64> {
        let cancel = &self.cancel;
        self.relayed.store(true, Ordering::Relaxed);
        let two_lines = other.is_some();
        let mut input = cancellable(cancel, side(other, session).reader(source, 0)).await?;
        let mut output = cancellable(cancel, session.writer(part, 0)).await?;
        let most = size.and_then(|s| usize::try_from(s).ok());
        let mut buffer = vec![0; CHUNK.min(most.unwrap_or(CHUNK).max(1))];
        let mut written = 0;
        loop {
            // 兩條資料連線開著時不能停在中間（FTP）。
            if !two_lines {
                self.hold().await;
            }
            let read = cancellable(cancel, input.read(&mut buffer)).await?;
            if read == 0 {
                break;
            }
            cancellable(cancel, output.write(&buffer[..read])).await?;
            written += read as u64;
            self.count(sent, read as u64);
        }
        cancellable(cancel, input.finish()).await?;
        cancellable(cancel, output.finish()).await?;
        if size.is_some_and(|size| written != size) {
            return Err(Fail::other(fm_core::t!(net::copy_source_changed)));
        }
        Ok(written)
    }

    /// 暫時檔換成正式名稱。
    async fn settle_in(
        &self,
        session: &mut Box<dyn Session>,
        file: &File,
        part: &RemotePath,
        dest: &RemotePath,
        size: u64,
    ) -> std::result::Result<(), Failed> {
        let _busy = self.shared.committing();
        let mut refused = false;
        let mut aside = None;
        let placed = put_in_place(
            session,
            part,
            dest,
            file.replace,
            &self.cancel,
            &mut refused,
            &mut aside,
        )
        .await;
        match placed {
            Ok(None) => Ok(()),
            Ok(Some(kept)) => Err((
                Problem::left(None, fm_core::t!(net::copy_backup_stays(&kept))),
                None,
            )),
            Err(Problem::Failed(fail)) => {
                let no_rename = refused
                    && !fail.lost
                    && matches!(fail.kind, FailKind::Denied | FailKind::Unsupported);
                let fail = if no_rename {
                    Fail::new(fail.kind, fm_core::t!(net::copy_no_rename))
                } else {
                    fail
                };
                Err((fail.into(), Some(part.clone())))
            }
            // 改名送出後不知道結果：重新連上看，不重送、不動正式檔。
            Err(Problem::Uncertain(message)) => {
                if let Some(backup) = aside {
                    return self.recover(message, part, dest, &backup, size, file).await;
                }
                match self.renamed(part, dest, size, file.replace).await {
                    Some(true) if file.replace.is_some() && !session.can_replace() => {
                        Err((Problem::left(None, message), None))
                    }
                    Some(true) => Ok(()),
                    Some(false) => Err((
                        Fail::other(fm_core::t!(net::copy_not_renamed)).into(),
                        Some(part.clone()),
                    )),
                    None => Err((Problem::Uncertain(message), None)),
                }
            }
            Err(problem) => Err((problem, Some(part.clone()))),
        }
    }

    /// 兩次改名的取代途中斷線：重新連上看三個名字。舊檔絕不刪；看不準就不動，寫出名字。
    async fn recover(
        &self,
        message: String,
        part: &RemotePath,
        dest: &RemotePath,
        backup: &RemotePath,
        size: u64,
        file: &File,
    ) -> std::result::Result<(), Failed> {
        let look = async {
            let reconnect = !self.cancel.is_cancelled();
            let mut fresh = self.host.another(&self.shared, reconnect).await.ok()?;
            let temp = fresh.stat(part).await.ok()?;
            let old = fresh.stat(backup).await.ok()?;
            // 正式名最後看：看到空著就馬上改名，中間不插別的查詢。
            let there = fresh.stat(dest).await.ok()?;
            Some((fresh, temp, there, old))
        };
        let Some((mut fresh, temp, there, old)) =
            tokio::time::timeout(CLEAR_FIRST, look).await.ok().flatten()
        else {
            return Err((Self::with_left(Problem::Uncertain(message), part), None));
        };
        match (old, temp, there) {
            // 舊檔沒有被改名。
            (None, Some(_), Some(there))
                if file
                    .replace
                    .is_some_and(|seen| as_seen(&there, seen).is_ok()) =>
            {
                Err((
                    Fail::other(fm_core::t!(net::copy_not_renamed)).into(),
                    Some(part.clone()),
                ))
            }
            // 正式名空著、舊檔在備份名：改回來。
            (Some(old), Some(_), None)
                if file
                    .replace
                    .and_then(|(size, _)| size)
                    .is_none_or(|size| old.size == Some(size))
                    && matches!(
                        tokio::time::timeout(CLEAR_FIRST, fresh.rename(backup, dest)).await,
                        Ok(Ok(()))
                    ) =>
            {
                Err((
                    Fail::other(fm_core::t!(net::copy_not_renamed)).into(),
                    Some(part.clone()),
                ))
            }
            // 新檔已經就位：算成功，舊檔的備份留著並寫出來。
            (Some(_), None, Some(there)) if there.size == Some(size) => Err((
                Problem::left(None, fm_core::t!(net::copy_backup_stays(backup))),
                None,
            )),
            (_, Some(_), _) => Err((Self::with_left(Problem::Uncertain(message), part), None)),
            _ => Err((Problem::Uncertain(message), None)),
        }
    }

    /// 改名到底做了沒；看不出來是 `None`。
    async fn renamed(
        &self,
        part: &RemotePath,
        dest: &RemotePath,
        size: u64,
        replace: Option<(Option<u64>, Option<i64>)>,
    ) -> Option<bool> {
        let look = async {
            let reconnect = !self.cancel.is_cancelled();
            let mut fresh = self.host.another(&self.shared, reconnect).await.ok()?;
            let temp = fresh.stat(part).await.ok()?;
            let there = fresh.stat(dest).await.ok()?;
            match (temp, there) {
                (None, Some(there)) if there.size == Some(size) => Some(true),
                (Some(_), None) if replace.is_none() => Some(false),
                (Some(_), Some(there))
                    if replace.is_some_and(|seen| as_seen(&there, seen).is_ok()) =>
                {
                    Some(false)
                }
                _ => None,
            }
        };
        tokio::time::timeout(CLEAR_FIRST, look).await.ok().flatten()
    }
}
