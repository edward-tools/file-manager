`common.txt` 由 `tools/mkfreq` 產生：第一行是繁體常用字（Big5 可表示）、第二行是簡體常用字
（GB2312 漢字），各取字頻前 1500 名。只用來判斷舊 ZIP 的檔名編碼。

## 來源

### jieba `dict.txt`（字頻）

jieba 0.42.1，https://github.com/fxsjy/jieba ，MIT License。

Copyright (c) 2013 Sun Junyi

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

### OpenCC 字表（簡轉繁、台灣異體字）

Open Chinese Convert，https://github.com/BYVoid/OpenCC ，Apache License 2.0
（全文見 https://www.apache.org/licenses/LICENSE-2.0 ，原始碼裡附在 `LICENSE-Apache-2.0`）。Copyright © OpenCC contributors。
字表取自 crate `opencc-jieba-rs` 0.9.1（MIT，內附 OpenCC 字表並保留其授權）。
這裡只用來把字頻表的字換成繁體再排序。
