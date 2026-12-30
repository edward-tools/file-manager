"""英文手冊截圖用的虛構示範檔：target/manual-samples/Sample documents。

先跑中文那一組（cargo test -p fm-app --test manual_samples -- --ignored），
這裡把它們換成英文；PDF 另外寫一份（中文那份的字型不適合英文）。
"""
import shutil
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ZH = ROOT / "target" / "manual-samples" / "示範文件"
EN = ROOT / "target" / "manual-samples" / "Sample documents"

WORDS = {
    # Word
    "示範會議紀錄": "Sample meeting notes",
    "這一段有": "This paragraph has ",
    "與 &lt;符號&gt; &amp; 中文。": " and &lt;symbols&gt; &amp; accents like café.",
    "先看預算": "Review the budget",
    "再排時程": "Then plan the schedule",
    "清單裡的": "A list item with ",
    "第一件事": "First task",
    "第二件事": "Second task",
    "第三件事": "Third task",
    "項目": "Item",
    "負責人": "Owner",
    "場地": "Venue",
    "王小明": "Alex Chen",
    "以上。": "End of notes.",
    "粗體": "bold",
    "斜體": "italic",
    "、": " and ",
    "與": " and ",
    # PowerPoint
    "目標一：完成示範": "Goal 1: finish the demo",
    "目標二：收集意見": "Goal 2: collect feedback",
    "示範簡報": "Sample presentation",
    "第二張：時程": "Schedule",
    "階段": "Stage",
    "月份": "Month",
    "試做": "Pilot",
    "一月": "January",
    # Excel
    "品項": "Item",
    "日期": "Date",
    "達成率": "Achieved",
    "金額": "Amount",
    "蘋果": "Apples",
    "倉庫甲": "Warehouse A",
    "銷售": "Sales",
    "庫存": "Stock",
    # 網頁
    "示範網頁": "Sample page",
    "示範週報（虛構資料）": "Sample weekly report (made-up data)",
    "第 52 週": "Week 52",
    "，中文斷行與標點都要正常。": ", and line breaks and punctuation look right.",
    "示意圖": "Illustration",
    "數量": "Quantity",
    "香蕉": "Bananas",
    "外部連結（只顯示）": "External link (shown only)",
    'lang="zh-Hant"': 'lang="en"',
}


def translate(text):
    for old in sorted(WORDS, key=len, reverse=True):
        text = text.replace(old, WORDS[old])
    return text


def office(source, target):
    with zipfile.ZipFile(source) as src, zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as out:
        for name in src.namelist():
            data = src.read(name)
            if name.endswith((".xml", ".rels")):
                data = translate(data.decode("utf-8")).encode("utf-8")
            out.writestr(name, data)


def pdf():
    def words(size, x, y, text):
        text = text.replace("\\", r"\\").replace("(", r"\(").replace(")", r"\)")
        return f"BT /F1 {size} Tf {x} {y} Td ({text}) Tj ET\n"

    first = words(24, 60, 770, "Sample quarterly report (made-up data)")
    first += words(13, 60, 740, "This page has a table and a color block.")
    first += "0 0 0 RG 0.8 w\n"
    for y in (700, 672, 644, 616, 588):
        first += f"60 {y} m 420 {y} l S\n"
    for x in (60, 180, 300, 420):
        first += f"{x} 588 m {x} 700 l S\n"
    rows = [("Item", "Quantity", "Amount"), ("Apples", "12", "300"), ("Bananas", "3", "90"), ("Total", "15", "390")]
    for r, row in enumerate(rows):
        for c, cell in enumerate(row):
            first += words(13, 70 + c * 120, 681 - r * 28, cell)
    first += "0.2 0.5 0.85 rg 60 300 360 200 re f\n"
    second = words(24, 60, 520, "Page 2: landscape") + "0.9 0.45 0.2 rg 60 120 700 300 re f\n"
    third = words(24, 60, 770, "Page 3: portrait again")

    def page(size, content):
        return (f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] "
                f"/Resources << /Font << /F1 3 0 R >> >> /Contents {content} 0 R >>")

    def stream(text):
        return f"<< /Length {len(text)} >>\nstream\n{text}\nendstream"

    objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [4 0 R 5 0 R 6 0 R] /Count 3 >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        page("595 842", 7),
        page("842 595", 8),
        page("595 842", 9),
        stream(first),
        stream(second),
        stream(third),
    ]
    out = b"%PDF-1.5\n"
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += f"{number} 0 obj\n{body}\nendobj\n".encode("ascii")
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode("ascii")
    out += "".join(f"{o:010} 00000 n \n" for o in offsets).encode("ascii")
    out += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode("ascii")
    return out


def main():
    if EN.exists():
        shutil.rmtree(EN)
    EN.mkdir(parents=True)
    office(ZH / "會議紀錄.docx", EN / "Meeting notes.docx")
    office(ZH / "銷售表.xlsx", EN / "Sales.xlsx")
    office(ZH / "簡報.pptx", EN / "Presentation.pptx")
    (EN / "Quarterly report.pdf").write_bytes(pdf())
    shutil.copy(ZH / "有密碼.pdf", EN / "Password protected.pdf")
    page = translate((ZH / "週報.html").read_text(encoding="utf-8"))
    for name in ("Weekly report.html", "Exported data.xls"):
        (EN / name).write_text(page, encoding="utf-8", newline="\n")
    # 網頁用到的樣式與圖。
    zh_files = {"季報.pdf", "有密碼.pdf", "會議紀錄.docx", "舊版文件.doc", "銷售表.xlsx", "舊版銷售表.xls",
                "簡報.pptx", "舊版簡報.ppt", "週報.html", "匯出資料.xls", "說明.md", "清單.csv", "備忘.txt"}
    for extra in ZH.iterdir():
        if extra.name not in zh_files:
            if extra.suffix == ".css":
                (EN / extra.name).write_text(translate(extra.read_text(encoding="utf-8")), encoding="utf-8")
            else:
                shutil.copy(extra, EN / extra.name)
    (EN / "Notes.md").write_text(
        "# Sample project\n\nThis is a **made-up** document.\n\n## Tasks\n\n- Tidy the data\n- Produce reports\n"
        "  - once a week\n\n> Previewing never changes the file.\n\n| Item | Status |\n|---|---|\n"
        "| Data | Done |\n| Reports | In progress |\n",
        encoding="utf-8", newline="\n",
    )
    (EN / "Price list.csv").write_text(
        'Item,Quantity,Price,Note\n"Apples, Fuji",12,35,\nBananas,6,18,just ripe\nMilk,2,95,keep cold\nEggs,1,88,\n',
        encoding="utf-8", newline="\n",
    )
    (EN / "Memo.txt").write_text(
        "Sample memo\r\n1. Draft due Wednesday\r\n2. Meeting on Friday\r\n", encoding="utf-8", newline=""
    )
    print(EN)


if __name__ == "__main__":
    main()
