"""產生 docs/安裝與使用說明.html 與 docs/user-guide.html（英文）。

先跑 tools/manual-patched-exe.py，再跑 tools/manual-shots.ps1 -Lang zh、-Lang en
（圖在 target/manual-shots/ 與 target/manual-shots/en/），最後：
    python tools/manual-build.py
安裝檔語言畫面不能從這裡拍，放在 tools/manual-images/。
圖片裁掉視窗外的黑邊、降到 256 色、轉成無損 WebP、用 base64 內嵌。
"""
import base64
import html
import io
import re
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
SHOTS = ROOT / "target" / "manual-shots"
IMAGES = ROOT / "tools" / "manual-images"
# 語言：範本、輸出、圖的資料夾、放大按鈕的說法。
MANUALS = {
    "zh": ("manual-template.html", "安裝與使用說明.html", SHOTS, "放大圖片"),
    "en": ("manual-template-en.html", "user-guide.html", SHOTS / "en", "Enlarge picture"),
}


def patch_ai(image, lang):
    """AI 視窗的指令框寫的是截圖時開程式的資料夾，換成一般安裝位置。座標以 1393 寬的圖為準；英文的說明文字多幾行，框低 36。"""
    k = image.width / 1393
    draw = ImageDraw.Draw(image)
    dy = 36 if lang == "en" else 0
    background = image.getpixel((int(1030 * k), int((508 + dy) * k)))  # 指令框裡的空白處
    draw.rectangle((int(352 * k), int((495 + dy) * k), int(1040 * k), int((522 + dy) * k)), fill=background)
    font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", round(14 * k))
    line = 'claude mcp add --scope user fm -- "C:\\Users\\demo\\AppData\\Local\\Programs\\FileManagerFm\\fm-ai.exe" mcp'
    size = font.size
    while size > 8 and draw.textlength(line, font=font) > 680 * k:
        size -= 1
        font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", size)
    draw.text((int(358 * k), int((508 + dy) * k)), line, font=font, fill=(32, 34, 38), anchor="lm")


# 預覽的圖本來就是裁好的一塊（拍的是虛構的樣本檔），不再裁框。
CROPPED = {
    "preview-pdf", "preview-pdf-dark", "preview-pdf-locked", "preview-docx", "preview-doc",
    "preview-xlsx", "preview-xls", "preview-pptx", "preview-ppt", "preview-md",
    "preview-csv-real", "preview-txt", "preview-html", "preview-html-src", "preview-fake",
    "installer-language", "lang-first",
    "tm-holders", "tm-report", "ai-plan", "ai-plan-run", "ai-plan-ask", "ai-plan-stopped",
}


def patch_about(image, lang):
    """關於視窗寫的是截圖時的資料夾與作者名字：換成一般安裝位置，名字那行拿掉。"""
    k = image.width / 1393
    draw = ImageDraw.Draw(image)
    fill = image.getpixel((int(990 * k), int(450 * k)))
    draw.rectangle((int(450 * k), int(388 * k), int(990 * k), int(496 * k)), fill=fill)
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", round(16.5 * k))
    labels = {
        "zh": ("安裝位置：", "設定與紀錄：", "授權：MIT"),
        "en": ("Install location: ", "Settings and records: ", "License: MIT"),
    }[lang]
    lines = [
        labels[0] + "%LOCALAPPDATA%\\Programs\\FileManagerFm",
        labels[1] + "%LOCALAPPDATA%\\FileManagerFm",
        labels[2],
    ]
    for index, line in enumerate(lines):
        draw.text((int(454 * k), int((401 + 27 * index) * k)), line, font=font, fill=(32, 34, 38), anchor="lm")


def data_uri(lang, name):
    shots = MANUALS[lang][2]
    source = shots / f"{name}.png"
    if name == "installer-language":
        source = IMAGES / f"{name}.png"
    image = Image.open(source).convert("RGB")
    if name == "ai":
        patch_ai(image, lang)
    if name == "about":
        patch_about(image, lang)
    if name not in CROPPED:
        # 左右與底下各裁掉視窗外的框（隨螢幕縮放比例不同）。
        edge = round(12 * image.width / 1949) if image.width < 1949 else 12
        image = image.crop((edge, 0, image.width - edge, image.height - edge))
    # 降到 256 色再無損壓：介面截圖看不出差別，檔案小兩成。
    image = image.quantize(256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).convert("RGB")
    buffer = io.BytesIO()
    image.save(buffer, "WEBP", lossless=True, quality=100, method=6)
    encoded = base64.b64encode(buffer.getvalue()).decode("ascii")
    return f"data:image/webp;base64,{encoded}", image.size


def picture(name, alt, images, zoom):
    uri, (width, height) = images[name].result()
    return (
        f'<button type="button" class="zoom" aria-label="{zoom}">'
        f'<img src="{uri}" width="{width}" height="{height}" alt="{html.escape(alt)}">'
        f"</button>"
    )


def build(lang, pool):
    template, out, _, zoom = MANUALS[lang]
    text = (ROOT / "tools" / template).read_text(encoding="utf-8")
    images = {
        key: pool.submit(data_uri, lang, key)
        for key in {m.split("|")[0] for m in re.findall(r"<!--(?:shot|img):(.*?)-->", text)}
    }

    def shot(match):
        name, alt, caption = match.group(1).split("|")
        narrow = {"installer-language": 360, "lang-first": 360, "tm-holders": 420, "ai-plan": 520}
        small = f' style="max-width:{narrow[name]}px"' if name in narrow else ""
        return (
            f'<figure class="shot"{small}>{picture(name, alt, images, zoom)}'
            f"<figcaption>{caption}</figcaption></figure>"
        )

    def bare(match):
        name, alt = match.group(1).split("|")
        return picture(name, alt, images, zoom)

    text = re.sub(r"<!--shot:(.*?)-->", shot, text)
    text = re.sub(r"<!--img:(.*?)-->", bare, text)
    target = ROOT / "docs" / out
    target.parent.mkdir(exist_ok=True)
    target.write_text(text, encoding="utf-8", newline="\n")
    print(f"{target}  {target.stat().st_size / 1024 / 1024:.2f} MB")


def main():
    pool = ThreadPoolExecutor(8)
    for lang in sys.argv[1:] or list(MANUALS):
        build(lang, pool)


if __name__ == "__main__":
    main()
