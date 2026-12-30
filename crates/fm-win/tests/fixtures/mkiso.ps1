param([string]$Src, [string]$Out, [int]$Fs = 4, [int]$Rev = 0x102)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System; using System.IO; using System.Runtime.InteropServices; using System.Runtime.InteropServices.ComTypes;
public static class IsoCopy {
  public static void Save(object stream, string path) {
    var s = (IStream)stream; var buf = new byte[1 << 20]; var pn = Marshal.AllocHGlobal(4);
    using (var f = File.Create(path)) {
      while (true) { s.Read(buf, buf.Length, pn); int n = Marshal.ReadInt32(pn); if (n == 0) break; f.Write(buf, 0, n); }
    }
    Marshal.FreeHGlobal(pn);
  }
}
"@
# IMAPI fails now and then when several processes create an image at the same time.
$turn = New-Object Threading.Mutex $false, 'Local\fm-test-mkiso'
try { [void]$turn.WaitOne() } catch [Threading.AbandonedMutexException] { }
try {
    $img = New-Object -ComObject IMAPI2FS.MsftFileSystemImage
    $img.FileSystemsToCreate = $Fs          # 1=ISO9660 2=Joliet 4=UDF
    if ($Fs -band 4) { $img.UDFRevision = $Rev }
    $img.FreeMediaBlocks = 0               # no media size limit
    $img.VolumeName = 'FMLAB'
    $img.Root.AddTree($Src, $false)
    $res = $img.CreateResultImage()
    [IsoCopy]::Save($res.ImageStream, $Out)
    "wrote $Out $((Get-Item $Out).Length)"
} finally { $turn.ReleaseMutex() }
