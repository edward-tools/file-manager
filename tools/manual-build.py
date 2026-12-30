"""產生 docs/安裝與使用說明.html。

先跑 tools/manual-shots.ps1（圖在 target/manual-shots/），再跑：
    python tools/manual-build.py
圖片裁掉視窗外的黑邊、轉成無損 WebP、用 base64 內嵌。
"""
import base64
import html
import io
import re
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
SHOTS = ROOT / "target" / "manual-shots"
TEMPLATE = ROOT / "tools" / "manual-template.html"
OUT = ROOT / "docs" / "安裝與使用說明.html"


def patch_ai(image):
    """AI 視窗的指令框會顯示編譯用的路徑，換成一般安裝位置。"""
    draw = ImageDraw.Draw(image)
    background = image.getpixel((1400, 640))  # 指令框裡的空白處
    draw.rectangle((492, 628, 1456, 698), fill=background)
    font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 20)
    lines = [
        'claude mcp add --scope user fm -- "C:\\Users\\demo\\AppData\\Local\\',
        'Programs\\FileManagerFm\\fm-ai.exe" mcp',
    ]
    for index, line in enumerate(lines):
        draw.text((502, 636 + 31 * index), line, font=font, fill=(32, 34, 38))


# 預覽的圖拍的是真的樣本檔，資訊欄的「位置」會是編譯資料夾，換成虛構的路徑。
SAMPLES = {
    "preview-pdf": "季報.pdf",
    "preview-pdf-dark": "季報.pdf",
    "preview-pdf-locked": "有密碼.pdf",
    "preview-docx": "會議紀錄.docx",
    "preview-doc": "舊版文件.doc",
    "preview-xlsx": "銷售表.xlsx",
    "preview-xls": "舊版銷售表.xls",
    "preview-pptx": "簡報.pptx",
    "preview-ppt": "舊版簡報.ppt",
    "preview-md": "說明.md",
    "preview-csv-real": "清單.csv",
    "preview-txt": "備忘.txt",
    "preview-html": "週報.html",
    "preview-html-src": "週報.html",
    "preview-fake": "匯出資料.xls",
}


def patch_path(image, file):
    draw = ImageDraw.Draw(image)
    background = image.getpixel((645, 218))
    # 路徑折成兩行時，第二行靠右；下面那一列如果有左邊的欄名（編碼），就只有一行。
    def inked(left, right, above, below):
        return any(
            sum(abs(a - b) for a, b in zip(image.getpixel((x, y)), background)) > 120
            for x in range(left, right)
            for y in range(above, below)
        )

    two = inked(1440, 1495, 222, 240)
    top, bottom, middle = (182, 250, 218) if two else (194, 224, 208)
    draw.rectangle((712, top, 1505, bottom), fill=background)
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", 21)
    ink = (32, 34, 38) if sum(background) > 384 else (230, 232, 236)
    draw.text((1492, middle), f"D:\\示範文件\\{file}", font=font, fill=ink, anchor="rm")


def patch_about(image):
    """關於視窗寫的是編譯資料夾與作者名字：換成一般安裝位置，名字那行拿掉。"""
    draw = ImageDraw.Draw(image)
    draw.rectangle((632, 528, 1404, 712), fill=image.getpixel((1415, 620)))
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", 23)
    lines = [
        "安裝位置：%LOCALAPPDATA%\\Programs\\FileManagerFm",
        "設定與紀錄：%LOCALAPPDATA%\\FileManagerFm",
        "授權：MIT",
    ]
    for index, line in enumerate(lines):
        draw.text((637, 547 + 38 * index), line, font=font, fill=(32, 34, 38), anchor="lm")


def ai_dialog(name, image):
    """AI 確認視窗只留視窗本身；後面的側欄是真的磁碟，不可以進圖。"""
    if name == "ai-delete":
        return image.crop((520, 459, 1429, 872))
    # 上傳的來源路徑（兩行）換成一行虛構路徑，下面的內容往上接。
    draw = ImageDraw.Draw(image)
    draw.rectangle((545, 490, 1410, 556), fill=image.getpixel((540, 520)))
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", 23)
    draw.text((556, 508), "上傳：D:\\示範文件\\季報.pdf", font=font, fill=(32, 34, 38), anchor="lm")
    out = Image.new("RGB", (909, 565))
    out.paste(image.crop((520, 367, 1429, 527)), (0, 0))
    out.paste(image.crop((520, 558, 1429, 963)), (0, 160))
    return out


def previous(alt):
    """AI 確認視窗要手動截；沒有重截時沿用上一份手冊裡同一張（用圖說明認）。"""
    pattern = rf'<img src="(data:image/webp;base64,[^"]+)" width="(\d+)" height="(\d+)" alt="{re.escape(html.escape(alt))}">'
    found = re.search(pattern, OUT.read_text(encoding="utf-8"))
    if not found:
        raise SystemExit(f"沒有這張圖，上一份手冊裡也找不到：{alt}")
    return found.group(1), (int(found.group(2)), int(found.group(3)))


def data_uri(name, alt):
    if name in ("ai-delete", "ai-upload") and not (SHOTS / f"{name}.png").exists():
        return previous(alt)
    image = Image.open(SHOTS / f"{name}.png").convert("RGB")
    if name == "ai":
        patch_ai(image)
    if name == "about":
        patch_about(image)
    if name in ("ai-delete", "ai-upload"):
        image = ai_dialog(name, image)
    elif name in SAMPLES:
        # 這種圖本來就是裁好的一塊，不再裁框。
        patch_path(image, SAMPLES[name])
    else:
        # 左右與底下各裁掉 12 像素的框；圖的高度有兩種。
        image = image.crop((12, 0, image.width - 12, image.height - 12))
    buffer = io.BytesIO()
    image.save(buffer, "WEBP", lossless=True, quality=100, method=6)
    encoded = base64.b64encode(buffer.getvalue()).decode("ascii")
    return f"data:image/webp;base64,{encoded}", image.size


def picture(name, alt, images):
    uri, (width, height) = images[name, alt].result()
    return (
        f'<button type="button" class="zoom" aria-label="放大圖片">'
        f'<img src="{uri}" width="{width}" height="{height}" alt="{html.escape(alt)}">'
        f"</button>"
    )


def main():
    text = TEMPLATE.read_text(encoding="utf-8")
    pool = ThreadPoolExecutor(8)
    images = {
        key: pool.submit(data_uri, *key)
        for key in {tuple(m.split("|")[:2]) for m in re.findall(r"<!--(?:shot|img):(.*?)-->", text)}
    }

    def shot(match):
        name, alt, caption = match.group(1).split("|")
        return (
            f'<figure class="shot">{picture(name, alt, images)}'
            f"<figcaption>{caption}</figcaption></figure>"
        )

    def bare(match):
        name, alt = match.group(1).split("|")
        return picture(name, alt, images)

    text = re.sub(r"<!--shot:(.*?)-->", shot, text)
    text = re.sub(r"<!--img:(.*?)-->", bare, text)
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"{OUT}  {OUT.stat().st_size / 1024 / 1024:.2f} MB")


if __name__ == "__main__":
    main()
