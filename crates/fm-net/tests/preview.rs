//! 預覽：只讀開頭、不進傳輸清單、只用已經連著的連線。用記憶體假伺服器。

mod common;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use common::*;
use fm_core::net::{Command, Event, FailKind, Protocol};

async fn preview(rig: &mut Rig, at: &str, limit: u64) -> Result<(Vec<u8>, bool), FailKind> {
    let id = rig.id();
    rig.send(Command::Preview {
        id,
        site: "s1".into(),
        path: path(at),
        limit,
    });
    let mut got = Vec::new();
    loop {
        match rig.event().await {
            Event::PreviewData { id: i, data } if i == id => {
                got.extend(BASE64.decode(data).unwrap());
            }
            Event::Previewed { id: i, more } if i == id => return Ok((got, more)),
            Event::Failed { id: i, kind, .. } if i == id => return Err(kind),
            Event::Ask { .. } => panic!("預覽不可以跳出詢問"),
            _ => {}
        }
    }
}

async fn connected(protocol: Protocol) -> Rig {
    let mut rig = Rig::with(Setup {
        protocol,
        ..Setup::default()
    });
    let id = rig.list(None);
    rig.until(|e| matches!(e, Event::Listed { id: i, .. } if i == id).then_some(()))
        .await;
    rig
}

#[tokio::test]
async fn reads_only_the_head_and_says_when_there_is_more() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        let mut rig = connected(protocol).await;
        let data = bytes(700 * 1024, 7);
        rig.server.file("/home/big", &data);
        rig.server.file("/home/empty", b"");
        let head = preview(&mut rig, "/home/big", 300 * 1024).await.unwrap();
        assert_eq!(head, (data[..300 * 1024].to_vec(), true));
        // 剛好等於上限不算還有。
        let all = preview(&mut rig, "/home/big", data.len() as u64).await;
        assert_eq!(all.unwrap(), (data.clone(), false));
        let none = preview(&mut rig, "/home/empty", 10).await.unwrap();
        assert_eq!(none, (Vec::new(), false));
        assert!(preview(&mut rig, "/home/missing", 10).await.is_err());
        let again = preview(&mut rig, "/home/big", 1).await.unwrap();
        assert_eq!(again, (data[..1].to_vec(), true));
    }
}

#[tokio::test]
async fn reconnects_quietly_and_says_so_when_it_would_have_to_ask() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        // 不用問的（agent、金鑰、記住的密碼）：自己接回來。
        let mut rig = connected(protocol).await;
        rig.server.file("/home/a", b"x");
        rig.server.disconnect();
        let got = preview(&mut rig, "/home/a", 10).await;
        assert_eq!(got, Ok((b"x".to_vec(), false)));
    }
    let mut rig = Rig::with(Setup {
        password: Some("pw".into()),
        ..Setup::default()
    });
    rig.server.file("/home/a", b"x");
    let id = rig.list(None);
    let ask = rig
        .until(|e| match e {
            Event::Ask { ask, .. } => Some(ask),
            _ => None,
        })
        .await;
    rig.answer(ask, "pw", false);
    rig.until(|e| matches!(e, Event::Listed { id: i, .. } if i == id).then_some(()))
        .await;
    rig.server.disconnect();
    // `preview` 看到詢問會讓測試失敗。
    let got = preview(&mut rig, "/home/a", 10).await;
    assert_eq!(got, Err(FailKind::Other));
}
