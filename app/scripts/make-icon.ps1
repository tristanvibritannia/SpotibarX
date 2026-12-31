# Encode the approved SpotibarX logo as a multi-size Windows icon with alpha.
# Run from app\: powershell -File scripts\make-icon.ps1 [-Preview <folder>]
param([string]$Preview)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Set-Location (Split-Path $PSScriptRoot -Parent)

$source = [System.Drawing.Image]::FromFile((Join-Path (Get-Location) 'res\spotibarx-logo.png'))
$sizes = 16, 20, 24, 32, 40, 48, 64, 256
try {
    $frames = foreach ($s in $sizes) {
        $bmp = New-Object System.Drawing.Bitmap($s, $s, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $ms = New-Object System.IO.MemoryStream
        try {
            $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
            $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
            $g.DrawImage($source, 0, 0, $s, $s)
            $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
            if ($Preview) {
                New-Item -ItemType Directory -Force $Preview | Out-Null
                $bmp.Save((Join-Path $Preview "icon-$s.png"))
            }
            , @($s, $ms.ToArray())
        } finally {
            $ms.Dispose()
            $g.Dispose()
            $bmp.Dispose()
        }
    }
} finally {
    $source.Dispose()
}
$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$frames.Count)
$offset = 6 + 16 * $frames.Count
foreach ($f in $frames) {
    $s = $f[0]; $data = $f[1]
    $w.Write([byte]($(if ($s -ge 256) { 0 } else { $s }))); $w.Write([byte]($(if ($s -ge 256) { 0 } else { $s })))
    $w.Write([byte]0); $w.Write([byte]0); $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$data.Length); $w.Write([uint32]$offset)
    $offset += $data.Length
}
foreach ($f in $frames) { $w.Write([byte[]]$f[1]) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path (Get-Location) 'res\spotibarx.ico'), $out.ToArray())
"wrote res\spotibarx.ico ($($out.Length) bytes, $($frames.Count) sizes)"
