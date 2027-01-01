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
DEMO_LOCAL = r"C:\Users\demo\AppData\Local"
DEMO_INSTALL = DEMO_LOCAL + r"\Programs\FileManagerFm"
SCREEN_TEXT = (27, 36, 48)


def patch_ai(image, lang):
    """把截圖的 MCP 指令換成一般安裝位置，保留指令框內的兩行排版。"""
    draw = ImageDraw.Draw(image)
    top = {"zh": 476, "en": 554}[lang]
    background = image.getpixel((1030, top + 20))
    draw.rectangle((355, top, 1035, top + 41), fill=background)
    font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 15)
    prefix = 'claude mcp add --scope user fm -- "' + DEMO_LOCAL + "\\Programs\\"
    draw.text((359, top + 4), prefix, font=font, fill=SCREEN_TEXT, anchor="lt")
    draw.text((359, top + 26), 'FileManagerFm\\fm-ai.exe" mcp', font=font, fill=SCREEN_TEXT, anchor="lt")


# 這些圖只拍視窗的一部分，或已經另外裁過。
CROPPED = {
    "preview-pdf", "preview-pdf-dark", "preview-pdf-locked", "preview-docx", "preview-doc",
    "preview-xlsx", "preview-xls", "preview-pptx", "preview-ppt", "preview-md",
    "preview-csv-real", "preview-txt", "preview-html", "preview-html-src", "preview-fake",
    "installer-language", "lang-first", "pdf-search",
    "tm-holders", "tm-report", "ai-plan", "ai-plan-run", "ai-plan-ask", "ai-plan-stopped",
}


def patch_about(image, lang):
    """關於視窗寫的是截圖時的資料夾與作者名字：換成一般安裝位置，名字那行拿掉。"""
    draw = ImageDraw.Draw(image)
    settings = DEMO_LOCAL + r"\FileManagerFm"
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", 16, index=1)
    if lang == "zh":
        top = 394
        lines = ((394, "安裝位置：" + DEMO_INSTALL), (421, "設定與紀錄：" + settings), (448, "授權：MIT"))
    else:
        top = 384
        lines = (
            (384, "Install location: " + DEMO_LOCAL + "\\Programs\\"),
            (406, "FileManagerFm"),
            (433, "Settings and records: " + settings),
            (460, "License: MIT"),
        )
    draw.rectangle((454, top - 3, 1009, 500), fill=image.getpixel((1008, top)))
    for y, line in lines:
        draw.text((455, y), line, font=font, fill=SCREEN_TEXT, anchor="lt")


def patch_pdf_search(image, lang):
    """重拍前沿用舊圖，把操作列和預覽裡的暫存路徑換成示範資料夾。"""
    draw = ImageDraw.Draw(image)
    font = ImageFont.truetype("C:/Windows/Fonts/msjh.ttc", 15, index=1)
    folder, filename = {
        "zh": ("示範文件", "季報.pdf"),
        "en": ("Sample documents", "Quarterly report.pdf"),
    }[lang]
    path = "C:\\Users\\Public\\" + folder
    if lang == "zh":
        crumb = image.crop((589, 13, 678, 42))
        draw.rectangle((343, 13, 678, 41), fill=image.getpixel((690, 25)))
        image.paste(crumb, (344, 13))
    draw.rectangle((231, 150, 459, 175), fill=image.getpixel((455, 170)))
    draw.text((232, 155), "…\\" + folder, font=font, fill=(86, 98, 122), anchor="lt")
    background = image.getpixel((1301, 122))
    draw.rectangle((822 if lang == "en" else 840, 112, 1293, 135), fill=background)
    draw.rectangle((840, 198, 1293, 245 if lang == "en" else 229), fill=background)
    draw.text((1290, 116), path, font=font, fill=SCREEN_TEXT, anchor="rt")
    draw.text((1290, 207 if lang == "zh" else 214), path + "\\" + filename, font=font, fill=SCREEN_TEXT, anchor="rt")


def image_source(lang, name):
    shots = MANUALS[lang][2]
    if name == "installer-language":
        return IMAGES / f"{name}.png"
    return shots / f"{name}.png"


def prepare_image(source, lang, name):
    with Image.open(source) as original:
        image = original.convert("RGB")
        # 從舊手冊取出的圖已裁框、降色。
        if original.info.get("manual-embedded") == "1":
            return image
    if name == "ai":
        patch_ai(image, lang)
    elif name == "about":
        patch_about(image, lang)
    elif name == "pdf-search" and image.width == 1315:
        patch_pdf_search(image, lang)
    if name not in CROPPED:
        # 左右與底下各裁掉視窗外的框（隨螢幕縮放比例不同）。
        edge = round(12 * image.width / 1949) if image.width < 1949 else 12
        image = image.crop((edge, 0, image.width - edge, image.height - edge))
    # 降到 256 色再無損壓：介面截圖看不出差別，檔案小兩成。
    return image.quantize(256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).convert("RGB")


def data_uri(lang, name):
    image = prepare_image(image_source(lang, name), lang, name)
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
