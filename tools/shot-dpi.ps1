# 手冊截圖的圖一律是 125% 的像素大小，螢幕縮放是多少都一樣：
# 視窗照螢幕實際縮放撐到完整大小（超過螢幕也撐，不受工作區限制），存檔時再縮成 125%。
# 點擊座標仍照視窗實際的 DPI 換算（邏輯像素），不用改步驟。
$ShotScale = 1.25
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class ShotSize {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rt,B; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  // 面積平均縮小（4 個位元組一點）。雙三次會在文字邊緣生出大量中間色，無損壓縮後反而大三倍。
  public static byte[] Shrink(byte[] src, int sw, int sh, int dw, int dh) {
    var dst = new byte[dw * dh * 4];
    double fx = (double)sw / dw, fy = (double)sh / dh;
    var sum = new double[4];
    for (int y = 0; y < dh; y++) {
      double top = y * fy, bottom = Math.Min(sh, top + fy);
      for (int x = 0; x < dw; x++) {
        double left = x * fx, right = Math.Min(sw, left + fx), area = 0;
        Array.Clear(sum, 0, 4);
        for (int j = (int)top; j < bottom; j++) {
          double h = Math.Min(j + 1, bottom) - Math.Max(j, top);
          for (int i = (int)left; i < right; i++) {
            double a = h * (Math.Min(i + 1, right) - Math.Max(i, left));
            int p = (j * sw + i) * 4; area += a;
            for (int c = 0; c < 4; c++) sum[c] += src[p + c] * a;
          }
        }
        int q = (y * dw + x) * 4;
        for (int c = 0; c < 4; c++) dst[q + c] = (byte)Math.Round(sum[c] / area);
      }
    }
    return dst;
  }
  // width、height 是內容的邏輯大小（設定檔裡那兩個數字）。
  public static string Set(IntPtr window, int width, int height) {
    double scale = GetDpiForWindow(window) / 96.0;
    R outer, client; GetWindowRect(window, out outer); GetClientRect(window, out client);
    int w = (int)Math.Round(width * scale) + (outer.Rt - outer.L) - client.Rt;
    int h = (int)Math.Round(height * scale) + (outer.B - outer.T) - client.B;
    // NOMOVE | NOZORDER | NOACTIVATE | NOSENDCHANGING
    SetWindowPos(window, IntPtr.Zero, 0, 0, w, h, 0x0416);
    GetClientRect(window, out client);
    return client.Rt + "x" + client.B + " at " + scale;
  }
}
"@

# 把拍到的圖縮成 125%；螢幕本來就是 125% 時原樣回傳。
function Resize-Shot($bitmap, $window) {
    $factor = $ShotScale / ([ShotSize]::GetDpiForWindow($window) / 96.0)
    if ([Math]::Abs($factor - 1) -lt 0.001) { return $bitmap }
    $w = [int][Math]::Round($bitmap.Width * $factor)
    $h = [int][Math]::Round($bitmap.Height * $factor)
    $format = [System.Drawing.Imaging.PixelFormat]::Format32bppArgb
    $small = New-Object System.Drawing.Bitmap $w, $h, $format
    $from = $bitmap.LockBits((New-Object System.Drawing.Rectangle 0, 0, $bitmap.Width, $bitmap.Height), 'ReadOnly', $format)
    $bytes = New-Object byte[] ($bitmap.Width * $bitmap.Height * 4)
    [System.Runtime.InteropServices.Marshal]::Copy($from.Scan0, $bytes, 0, $bytes.Length)
    $bitmap.UnlockBits($from)
    $result = [ShotSize]::Shrink($bytes, $bitmap.Width, $bitmap.Height, $w, $h)
    $to = $small.LockBits((New-Object System.Drawing.Rectangle 0, 0, $w, $h), 'WriteOnly', $format)
    [System.Runtime.InteropServices.Marshal]::Copy($result, 0, $to.Scan0, $result.Length)
    $small.UnlockBits($to)
    $bitmap.Dispose()
    $small
}
