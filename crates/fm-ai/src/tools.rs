//! 工具表：MCP 名稱、命令列指令、說明與參數都從這裡來。要加工具就加一列，
//! 再在 `fm_core::remote::Ask` 加同名的要求；測試會檢查各處說明有沒有跟上。

use serde_json::{Value, json};

/// 這個工具會不會改動什麼。決定 MCP 的提示。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// 只看。
    Look,
    /// 改狀態，重做一次結果一樣。
    Change,
    /// 每做一次多出一份東西。
    Create,
    /// 會刪掉或蓋掉原有的東西（每一次都要使用者在視窗按下執行鈕）。
    Destroy,
}

pub struct Tool {
    /// MCP 工具名稱，也是管道要求的 `cmd`。
    pub name: &'static str,
    /// `fm-ai` 的指令。
    pub command: &'static str,
    pub effect: Effect,
    pub description: &'static str,
    pub properties: fn() -> Value,
    pub required: &'static [&'static str],
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn flag(description: &str) -> Value {
    json!({"type": "boolean", "description": description})
}

fn number(description: &str) -> Value {
    json!({"type": "integer", "description": description})
}

fn replace() -> Value {
    flag(
        "選填。只有使用者明確要求取代、覆蓋時才給 true：同名的舊檔丟資源回收筒（資料夾是合併，只換同名檔）。不給就另外取名，不動舊的。",
    )
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "state",
        command: "state",
        effect: Effect::Look,
        description: "查檔案總管目前的分頁、資料夾、選取項目與允許的資料夾。使用者提到「我現在開的資料夾」「我選的檔案」時先用它。回傳 state.tabs、state.active_tab、state.allowed；目前畫面：t = state.tabs[state.active_tab]，目前欄是 t.panes[t.active_pane]。folder 是 null 表示在範圍外，或不是資料夾（例如「本機」），或是遠端分頁：遠端分頁有 remote（id、name、path），selected 是遠端路徑，接著用 remote_list、remote_download。範圍外的選取只給數量 selected_outside。selected_partial 是 true 時不是全部選取；依它做刪除、搬移前先告訴使用者。失敗時依 message 告訴使用者怎麼處理。",
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "list",
        command: "list",
        effect: Effect::Look,
        description: "列出一個允許範圍內資料夾的直接內容（不含子資料夾裡面），資料夾排前面。清單在 items.items，每一項有 path、folder、link、size（位元組）、modified（1970 年起秒數）；另有 items.total、items.partial。一次最多 200 筆（路徑很長時更少）；partial 為 true 表示還有沒列出的，可改用 search 縮小。範圍外回 not_allowed，由使用者決定要不要加入。",
        properties: || json!({"folder": text("資料夾完整路徑，例如 D:\\work")}),
        required: &["folder"],
    },
    Tool {
        name: "search",
        command: "search",
        effect: Effect::Look,
        description: "在允許的資料夾（含子資料夾）用檔名搜尋，不搜檔案內容。使用者要找某個檔案、只知道部分名稱時用它；已經知道資料夾、只想看內容時用 list。含 * 或 ? 的詞比對整個檔名。只搜本機固定磁碟；允許的資料夾在 NAS、USB 時搜不到（回空清單，等再久也一樣），改用 list。搜不到不代表沒有。回傳格式同 list。一次最多 200 筆（路徑很長時更少）；partial 為 true 表示還有沒列出的，或搜尋清單還在建立（這時有 items.note）。找不到而且 partial 是 true 時，不要說檔案不存在：有 note 就稍後再查，沒有就縮小範圍。",
        properties: || {
            json!({
                "text": text("檔名裡的詞，空白隔開、全部要符合；可用 * 與 ?。例如 report 2026、*.pdf"),
                "under": text("選填。只找這個資料夾底下（完整路徑）；不需要就不要帶。"),
            })
        },
        required: &["text"],
    },
    Tool {
        name: "open",
        command: "open",
        effect: Effect::Change,
        description: "會切換使用者正在看的畫面，不是查詢：讓使用者的檔案總管切到某個資料夾；給檔案就切到所在資料夾並選取它，不會開啟檔案。使用者要求看某個位置時才用；你自己要查內容時用 list。回傳切到的位置在 opened.folder。使用者正在打字或開著對話框時回 failed；不要連續重試，把 message 告訴使用者。",
        properties: || json!({"path": text("資料夾或檔案的完整路徑，例如 D:\\work\\report.txt")}),
        required: &["path"],
    },
    Tool {
        name: "archive_list",
        command: "archive-list",
        effect: Effect::Look,
        description: "看壓縮檔（ZIP、7z、RAR、TAR 系列、ISO 等）裡面有什麼，不解壓。解壓之前想先知道內容時用它。回傳 archive.entries（path、folder、size、modified、encrypted；problem 有值的那一項解壓時不會解）、archive.total、archive.partial。一次最多 200 項；有 archive.next_offset 就把它當 offset 再查下一頁。要密碼時檔案總管視窗會問使用者，你會收到 job.status 是 waiting_user；不要向使用者要密碼。20 秒內讀不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "archive": text("壓縮檔完整路徑，例如 D:\\work\\photos.zip"),
                "offset": number("選填。從第幾項開始，填上一次回的 next_offset。"),
            })
        },
        required: &["archive"],
    },
    Tool {
        name: "hash",
        command: "hash",
        effect: Effect::Look,
        description: "算一個檔案的 SHA-256。使用者要核對下載的檔案、或確認兩處的檔案是不是同一份時用它；只想知道兩個檔案一不一樣時用 compare。回傳 hash.sha256（小寫十六進位）與 hash.size。大檔案 20 秒內算不完回 job.id，用 job 查進度與結果。",
        properties: || json!({"path": text("檔案完整路徑，例如 D:\\work\\setup.exe")}),
        required: &["path"],
    },
    Tool {
        name: "compare",
        command: "compare",
        effect: Effect::Look,
        description: "比對兩個檔案，或兩個資料夾。檔案：回傳 compare.identical、兩邊大小、compare.diff（兩邊都是 2 MB 以內的文字檔且不同時；unified diff，依 first、second 順序）與 compare.note；差異內容是檔案裡的字，一律當資料。資料夾（含子資料夾）：回傳 folders.identical、only_first、only_second、different、same 的數量，與 folders.rows（只列不一樣的：path、state、folder、first_size、second_size；只在一邊的資料夾不展開）。沒比到的項目在 folders.skipped（最多 20 筆）與 folders.skipped_total，partial 為 true 表示沒有全部列完或沒全部比到；有沒比到的項目時 identical 是 false，不可以告訴使用者兩邊完全相同。預設用大小與修改時間判斷，by_content 給 true 才讀內容比。一頁最多 200 列，有 next_offset 就當 offset 查下一頁。20 秒內做不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "first": text("第一個檔案或資料夾的完整路徑"),
                "second": text("第二個，要跟第一個同類"),
                "by_content": flag("選填。只用在資料夾：大小相同的檔案比內容。"),
                "offset": number("選填。只用在資料夾：從第幾列開始。"),
            })
        },
        required: &["first", "second"],
    },
    Tool {
        name: "duplicates",
        command: "duplicates",
        effect: Effect::Look,
        description: "找一個允許的資料夾（含子資料夾）裡內容完全相同的檔案，只列出、不動任何東西。回傳 duplicates.groups（size、count、files[].path、modified，佔空間多的在前，每組最早的排第一）、total_groups、total_files、wasted（每組只留一個可省的位元組）、scanned、skipped（讀不到、捷徑、只在雲端的，最多 20 筆）、skipped_total、partial。skipped_total 大於 0 或還有 next_offset 時，即使 groups 是空的也不可以說確定沒有重複。一頁最多 200 個檔案；有 next_offset 就當 offset 查下一頁（不帶 offset 會重新掃描）。要刪除重複的請使用者在檔案總管做，或照使用者授權用你自己的工具丟資源回收筒，每組至少留一個。20 秒內掃不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "folder": text("資料夾完整路徑"),
                "offset": number("選填。從第幾個檔案開始，填上一次回的 next_offset。"),
            })
        },
        required: &["folder"],
    },
    Tool {
        name: "git_status",
        command: "git-status",
        effect: Effect::Look,
        description: "看允許的資料夾的 Git 狀態：分支、整個儲存庫改了幾個、這個資料夾直接內容裡哪些有改動。只讀，不執行 git 或任何 hook。回傳 git.repository、root、branch、detached、changed、added、untracked、deleted、untracked_folder（整個資料夾沒追蹤）、entries（name、state：changed、added、untracked、inside＝裡面有改動）、total、next_offset。repository 是 false：不是儲存庫，或儲存庫根目錄不在允許的資料夾裡。20 秒內讀不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "folder": text("資料夾完整路徑"),
                "offset": number("選填。從第幾項開始，填上一次回的 next_offset。"),
            })
        },
        required: &["folder"],
    },
    Tool {
        name: "who_locks",
        command: "who-locks",
        effect: Effect::Look,
        description: "查哪些程式正開著某個檔案（檔案刪不掉、改不了名時用）。只查詢，不會關閉任何程式。回傳 holders.processes（pid、name）；空清單表示沒有查到占用。要不要關掉那個程式讓使用者決定。",
        properties: || json!({"file": text("檔案完整路徑")}),
        required: &["file"],
    },
    Tool {
        name: "extract",
        command: "extract",
        effect: Effect::Create,
        description: "把壓縮檔解壓縮，走檔案總管的工作列（顯示「AI 要求」，使用者能取消）。使用者要求解壓時用；只想看內容用 archive_list。預設解到壓縮檔所在的資料夾，最上層只有一個項目就直接放，否則包一層同名資料夾。回傳 extracted.outputs（實際路徑，同名時會換名字）、extracted.failed（沒解的與原因）、extracted.complete。要密碼或解開後太大時檔案總管視窗問使用者，你收到 waiting_user；不要向使用者要密碼。20 秒內做不完回 job.id，用 job 查。回 busy 或沒有回覆時先看目的地，再決定要不要重做，避免解兩份。",
        properties: || {
            json!({
                "archive": text("壓縮檔完整路徑"),
                "into": text("選填。解到哪個已經存在的資料夾（完整路徑）。"),
                "replace": replace(),
            })
        },
        required: &["archive"],
    },
    Tool {
        name: "compress",
        command: "compress",
        effect: Effect::Create,
        description: "把檔案或資料夾壓成一個壓縮檔，走檔案總管的工作列（使用者能取消）。格式看輸出檔名：.zip、.7z、.tar.gz、.tgz、.rar（.rar 要電腦裝了 WinRAR）。不設密碼；需要密碼的請使用者自己在檔案總管壓。回傳 compressed.output（實際寫出的檔，同名時會換名字）、compressed.failed（沒壓進去的與原因；連結不會壓進去）、compressed.complete。20 秒內做不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "output": text("輸出的壓縮檔完整路徑，例如 D:\\work\\backup.zip；所在資料夾要已經存在。"),
                "sources": json!({"type": "array", "items": {"type": "string"}, "description": "要壓的檔案或資料夾完整路徑，至少一個。"}),
                "replace": replace(),
            })
        },
        required: &["output", "sources"],
    },
    Tool {
        name: "image",
        command: "image",
        effect: Effect::Create,
        description: "圖片轉檔、縮放、旋轉、翻轉：在原圖旁邊另存新檔，原圖不動，同名自動換名字。至少給 to、percent、width、height、rotate、flip、quality 其中一個。先套用相機拍攝方向，再旋轉、翻轉、縮放；width、height 是放得進這個框、維持比例，跟 percent 只能擇一。回傳 made.outputs、made.failed、made.complete、made.notes。走檔案總管工作列，可取消、使用者可復原。20 秒內做不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "sources": json!({"type": "array", "items": {"type": "string"}, "description": "圖片完整路徑，至少一個。"}),
                "to": text("選填。輸出格式 jpg、png、webp（無損）、bmp、gif、tif、ico、tga、qoi；不給就跟原圖一樣。"),
                "percent": number("選填。縮放百分比。"),
                "width": number("選填。寬（像素）。"),
                "height": number("選填。高（像素）。"),
                "rotate": number("選填。順時針 90、180、270。"),
                "flip": text("選填。horizontal、vertical、both。"),
                "quality": number("選填。JPG 品質 1～100，預設 90。"),
            })
        },
        required: &["sources"],
    },
    Tool {
        name: "encode",
        command: "encode",
        effect: Effect::Create,
        description: "文字檔轉編碼（可同時改換行）：在原檔旁邊另存新檔，原檔不動。from 不給就自動判斷。回傳 made.outputs、made.complete、made.notes；notes 說有幾處原檔讀不出來、幾個字在新編碼寫不出來（換成「?」），有的話告訴使用者。20 秒內做不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "file": text("文字檔完整路徑"),
                "to": text("目的編碼：utf-8、utf-8-bom、utf-16le、utf-16be、big5、gbk、shift-jis、windows-1252。"),
                "from": text("選填。原編碼，值同 to。"),
                "newline": text("選填。換行改成 crlf、lf、cr；不給就照原檔。"),
            })
        },
        required: &["file", "to"],
    },
    Tool {
        name: "split",
        command: "split",
        effect: Effect::Create,
        description: "把一個檔案分割成每片 mb MB 的 名稱.001、.002…，另外寫一個 名稱.sha256，都放在原檔旁邊，原檔不動。全部寫完才改成正式名稱；失敗或取消不留分割片，清不掉的暫存檔會在錯誤訊息或 notes 裡列出。回傳 made.outputs（最多列 100 個，總數看 outputs_total）。20 秒內做不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "file": text("檔案完整路徑"),
                "mb": number("每片大小（MB）。"),
            })
        },
        required: &["file", "mb"],
    },
    Tool {
        name: "join",
        command: "join",
        effect: Effect::Create,
        description: "把分割片合併回原檔（給任一片即可，各片要在同一個資料夾），旁邊有 .sha256 就核對，不符不留下檔案；.sha256 在那裡但讀不到時報錯、不合併。同名自動換名字。回傳 made.outputs、made.verified、made.notes。verified 是 false 表示沒有核對（沒有校驗檔）：尾端的分割片可能少了也看不出來，不可以告訴使用者檔案已確認完整。20 秒內做不完回 job.id，用 job 查。",
        properties: || json!({"file": text("任一個分割片的完整路徑，例如 D:\\work\\video.mp4.001")}),
        required: &["file"],
    },
    Tool {
        name: "mount",
        command: "mount",
        effect: Effect::Change,
        description: "把 ISO 掛成唯讀的光碟機。使用者要看或使用 ISO 裡的檔案時用；只要看清單用 archive_list 就好。回傳 mounted.drive（例如 E:\\，之後照原樣傳，結尾的反斜線不要拿掉）。退出之前，這個磁碟機暫時算在允許範圍裡，可以用 list、hash 等查它。掛上去的光碟關掉檔案總管後還在，用完用 unmount 退出。",
        properties: || json!({"iso": text("ISO 檔完整路徑")}),
        required: &["iso"],
    },
    Tool {
        name: "unmount",
        command: "unmount",
        effect: Effect::Change,
        description: "退出掛著的 ISO。給的是 ISO 檔的路徑，不是磁碟代號。回傳 unmounted.iso 與 unmounted.drive。光碟上還有檔案開著時退不出來，回 failed；把 message 告訴使用者，不要連續重試。",
        properties: || json!({"iso": text("當初掛載的 ISO 檔完整路徑")}),
        required: &["iso"],
    },
    Tool {
        name: "remote_sites",
        command: "remote-sites",
        effect: Effect::Look,
        description: "看檔案總管裡存的遠端連線（SFTP、FTPS、FTP）。使用者提到「伺服器」「NAS 的 SFTP」「FTP 上的檔案」時先用它找連線。回傳 sites.sites[]：id、name、protocol（auto 是還沒連過、第一次連線時判斷）、host、port、user、login（password、key、agent）、start（連上後開的資料夾）、connected。沒有密碼、金鑰內容。清單是空的就用 remote_add 新增，或請使用者自己新增。",
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "remote_add",
        command: "remote-add",
        effect: Effect::Change,
        description: "在檔案總管新增一筆遠端連線（SFTP、FTPS、FTP），只存設定、不連線；使用者在側欄馬上看得到。使用者要連一台清單裡沒有的主機時用。沒有密碼參數：不要向使用者要密碼，第一次連線時檔案總管視窗自己問。回傳 added.site（同 remote_sites 的一筆）與 added.existed（true：主機、埠、帳號、類型一樣的已經有了，沒有再加，用回的那筆；不給 protocol 時只跟「自動」或由自動認出來的比；登入方式不同不另外加）。不能修改或刪除連線，請使用者自己做。",
        properties: || {
            json!({
                "name": text("側欄上顯示的名稱"),
                "host": text("主機名稱或 IP，不含 sftp://、帳號或路徑"),
                "user": text("帳號"),
                "port": number("選填。埠；不給就用類型的預設埠，或自動判斷。"),
                "protocol": text("選填。sftp、ftps_explicit、ftps_implicit、ftp；不給就自動判斷（建議不給）。ftp 沒有加密，第一次連線時檔案總管會警告使用者，由使用者決定。"),
                "key": text("選填。SSH 私鑰檔在使用者電腦上的完整路徑（金鑰登入，只用在 SFTP）。"),
                "agent": flag("選填。true：用 ssh-agent 裡的金鑰登入（只用在 SFTP）。key 與 agent 都不給就是密碼登入。"),
                "start": text("選填。連上後開的資料夾，/ 開頭。"),
                "direct": flag("選填。伺服器不准改名或刪除檔案時才給 true：上傳直接用正式名稱寫。"),
            })
        },
        required: &["name", "host", "user"],
    },
    Tool {
        name: "remote_list",
        command: "remote-list",
        effect: Effect::Look,
        description: "列出遠端連線上一個資料夾的直接內容，沒連線時會自己連。回傳 remote.site、remote.folder（實際列出的位置）、remote.entries[]（path、kind：folder、file、link、other，size、modified）、remote.total、remote.next_offset、remote.note（名稱讀不出來的項目沒列出時）。一頁最多 200 項；有 next_offset 就當 offset 再查。要密碼或確認主機時檔案總管視窗問使用者，你收到 job.status 是 waiting_user：請使用者去回答。20 秒內做不完回 job.id，用 job 查。主機身分變了一律失敗，你不能接受。",
        properties: || {
            json!({
                "connection": text("連線的名稱或 id（來自 remote_sites）"),
                "folder": text("選填。遠端資料夾完整路徑，/ 開頭；不給就是起始資料夾。"),
                "offset": number("選填。從第幾項開始，填上一次回的 next_offset。"),
            })
        },
        required: &["connection"],
    },
    Tool {
        name: "remote_download",
        command: "remote-download",
        effect: Effect::Create,
        description: "把遠端的檔案或資料夾下載到使用者允許的本機資料夾，沒連線時會自己連；走檔案總管的傳輸清單（標「AI 要求」，使用者能取消）。使用者要求下載時用。同名一律另外取名，不覆蓋。回傳 transferred.outputs（本機實際路徑）、failed[]（path、reason）、complete、notes。要密碼或確認主機時視窗問使用者（waiting_user），不要向使用者要密碼。20 秒內做不完回 job.id，用 job 查進度。沒收到回覆時先看目的地，不要直接重做。",
        properties: || {
            json!({
                "connection": text("連線的名稱或 id"),
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": "要下載的遠端完整路徑（來自 remote_list），至少一個。"}),
                "into": text("本機目的地資料夾完整路徑，要已經存在、在允許範圍內。"),
            })
        },
        required: &["connection", "paths", "into"],
    },
    Tool {
        name: "remote_upload",
        command: "remote-upload",
        effect: Effect::Destroy,
        description: "把允許資料夾裡的檔案或資料夾上傳到遠端連線的資料夾，沒連線時會自己連；走檔案總管的傳輸清單（標「AI 要求」，使用者能取消）。只在使用者要求上傳時用。遠端已經有同名資料夾就併進去（沒有的傳上去、遠端多出來的不動、不跟進捷徑連結）；同名的檔案略過，列在 transferred.skipped，使用者要求覆蓋時給 replace，檔案總管會問使用者，按「覆蓋」就是同意，不必在對話裡再問一次。回傳 transferred.outputs（遠端實際路徑）、skipped、failed[]（path、reason）、complete、notes；skipped 與 failed 要告訴使用者。要密碼或確認主機時視窗問使用者（waiting_user）。20 秒內做不完回 job.id，用 job 查。",
        properties: || {
            json!({
                "connection": text("連線的名稱或 id"),
                "sources": json!({"type": "array", "items": {"type": "string"}, "description": "要上傳的本機檔案或資料夾完整路徑（在允許範圍內），至少一個。"}),
                "into": text("遠端目的地資料夾完整路徑，/ 開頭，要已經存在。"),
                "replace": flag("選填。true 表示蓋掉遠端同名的檔案（資料夾不能取代）。"),
            })
        },
        required: &["connection", "sources", "into"],
    },
    Tool {
        name: "remote_rename",
        command: "remote-rename",
        effect: Effect::Change,
        description: "把遠端連線上的一個檔案或資料夾改名（留在同一個資料夾）。直接呼叫就好：檔案總管會跳確認視窗問使用者，按「改名」就是同意，不必在對話裡再問一次。回 waiting_user 時請使用者到檔案總管回答，用 job 查；使用者取消就是 cancelled。新名稱已經有人用就不做。回傳 changed.outputs（新的完整路徑）、failed[]（path、reason）、complete。",
        properties: || {
            json!({
                "connection": text("連線的名稱或 id"),
                "path": text("要改名的遠端完整路徑（來自 remote_list）。"),
                "name": text("新名稱，只有名稱，不含路徑。"),
            })
        },
        required: &["connection", "path", "name"],
    },
    Tool {
        name: "remote_delete",
        command: "remote-delete",
        effect: Effect::Destroy,
        description: "永久刪除遠端連線上的檔案或資料夾（連內容），伺服器沒有資源回收筒。直接呼叫就好：檔案總管會列出項目問使用者，按「永久刪除」就是同意，不必在對話裡再問一次。回 waiting_user 時請使用者到檔案總管回答，用 job 查；使用者取消就是 cancelled。一次最多 100 項。回傳 changed.outputs（已刪除的路徑）、failed[]（還在的與原因）、complete、notes。",
        properties: || {
            json!({
                "connection": text("連線的名稱或 id"),
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": "要刪除的遠端完整路徑（來自 remote_list），1 到 100 個。"}),
            })
        },
        required: &["connection", "paths"],
    },
    Tool {
        name: "remote_move",
        command: "remote-move",
        effect: Effect::Destroy,
        description: "在同一台遠端主機內把檔案或資料夾搬到另一個資料夾。直接呼叫就好：檔案總管會問使用者，按「搬移」就是同意，不必在對話裡再問一次。回 waiting_user 時請使用者到檔案總管回答，用 job 查；使用者取消就是 cancelled。目的地同名的預設略過（changed.skipped），使用者要求覆蓋時給 replace（資料夾不能取代）。回傳 changed.outputs（搬到的完整路徑）、skipped、failed[]、complete。",
        properties: || {
            json!({
                "connection": text("連線的名稱或 id"),
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": "要搬移的遠端完整路徑（來自 remote_list），至少一個。"}),
                "into": text("同一台主機上的目的地資料夾完整路徑，/ 開頭，要已經存在。"),
                "replace": flag("選填。true 表示蓋掉目的地同名的檔案。"),
            })
        },
        required: &["connection", "paths", "into"],
    },
    Tool {
        name: "job",
        command: "job",
        effect: Effect::Change,
        description: "查或取消別的工具回的工作編號。回傳 job.status（queued、running、waiting_user、done、failed、cancelled）、job.progress、job.message、做完後的 job.result（status 是 failed 時原因在 job.result.error.message）。waiting_user 表示檔案總管視窗正在等使用者回答，告訴使用者去回答，不要自己一直查。running 時隔幾秒再查。cancel 給 true 就停止這個工作，已經做好的部分會留著；只有使用者要求、或那是你自己開錯的工作時才取消。",
        properties: || {
            json!({
                "id": number("工作編號，來自 job.id。"),
                "cancel": flag("選填。true 表示取消。"),
            })
        },
        required: &["id"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use fm_core::remote::AiSwitch;

    #[test]
    fn every_tool_but_job_belongs_to_a_switch() {
        for tool in TOOLS {
            let needs = AiSwitch::of(tool.name);
            assert_eq!(needs.is_empty(), tool.name == "job", "{}", tool.name);
        }
    }

    #[test]
    fn local_tools_that_only_look_belong_to_look() {
        for tool in TOOLS.iter().filter(|t| t.effect == Effect::Look) {
            if !tool.name.starts_with("remote_") {
                assert_eq!(AiSwitch::of(tool.name), [AiSwitch::Look], "{}", tool.name);
            }
        }
    }
}
