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
    """AI 視窗的指令框寫的是截圖時開程式的資料夾，換成一般安裝位置。座標以 1393 寬的圖為準。"""
    k = image.width / 1393
    draw = ImageDraw.Draw(image)
    background = image.getpixel((int(1030 * k), int(474 * k)))  # 指令框裡的空白處
    draw.rectangle((int(352 * k), int(462 * k), int(1040 * k), int(486 * k)), fill=background)
    font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", round(12 * k))
    line = 'claude mcp add --scope user fm -- "C:\\Users\\demo\\AppData\\Local\\Programs\\FileManagerFm\\fm-ai.exe" mcp'
    size = font.size
    while size > 8 and draw.textlength(line, font=font) > 665 * k:
        size -= 1
        font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", size)
    draw.text((int(357 * k), int(474 * k)), line, font=font, fill=(32, 34, 38), anchor="lm")


# 預覽的圖本來就是裁好的一塊（拍的是虛構的樣本檔），不再裁框。
CROPPED = {
    "preview-pdf", "preview-pdf-dark", "preview-pdf-locked", "preview-docx", "preview-doc",
    "preview-xlsx", "preview-xls", "preview-pptx", "preview-ppt", "preview-md",
    "preview-csv-real", "preview-txt", "preview-html", "preview-html-src", "preview-fake",
}


def patch_about(image):
    """關於視窗寫的是截圖時的資料夾與作者名字：換成一般安裝位置，名字那行拿掉。"""
    k = image.width / 1393
    draw = ImageDraw.Draw(image)
    fill = image.getpixel((int(990 * k), int(450 * k)))
    draw.rectangle((int(450 * k), int(388 * k), int(990 * k), int(496 * k)), fill=fill)
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", round(16.5 * k))
    lines = [
        "安裝位置：%LOCALAPPDATA%\\Programs\\FileManagerFm",
        "設定與紀錄：%LOCALAPPDATA%\\FileManagerFm",
        "授權：MIT",
    ]
    for index, line in enumerate(lines):
        draw.text((int(454 * k), int((401 + 27 * index) * k)), line, font=font, fill=(32, 34, 38), anchor="lm")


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
    elif name not in CROPPED:
        # 左右與底下各裁掉視窗外的框（隨螢幕縮放比例不同）。
        edge = round(12 * image.width / 1949) if image.width < 1949 else 12
        image = image.crop((edge, 0, image.width - edge, image.height - edge))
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
