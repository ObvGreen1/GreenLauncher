# Renders the app icon: a blocky green "G" on a black rounded square.
Add-Type -AssemblyName System.Drawing
$art = ' #### ', '#     ', '#     ', '#  ###', '#    #', ' #### '
function render([int]$size) {
    $bmp = New-Object Drawing.Bitmap($size, $size)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $edge = [Math]::Max(1.0, $size / 32.0)
    $d = $size * 0.44
    $w = $size - $edge
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    $path.AddArc($edge / 2, $edge / 2, $d, $d, 180, 90)
    $path.AddArc($edge / 2 + $w - $d, $edge / 2, $d, $d, 270, 90)
    $path.AddArc($edge / 2 + $w - $d, $edge / 2 + $w - $d, $d, $d, 0, 90)
    $path.AddArc($edge / 2, $edge / 2 + $w - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    $g.FillPath([Drawing.Brushes]::Black, $path)
    # A thin rim keeps the shape visible on a dark taskbar.
    $g.DrawPath((New-Object Drawing.Pen([Drawing.Color]::FromArgb(255, 0x3d, 0x62, 0x22), $edge)), $path)
    $g.SmoothingMode = 'None'
    $cell = [Math]::Floor($size * 0.75 / 6)
    $off = [Math]::Floor(($size - 6 * $cell) / 2)
    for ($y = 0; $y -lt 6; $y++) {
        for ($x = 0; $x -lt 6; $x++) {
            if ($art[$y][$x] -ne '#') { continue }
            $rgb = if ($y -eq 0) { 0x9b, 0xdc, 0x58 } elseif ($y -eq 5) { 0x66, 0x9f, 0x33 } else { 0x7f, 0xc2, 0x42 }
            $brush = New-Object Drawing.SolidBrush([Drawing.Color]::FromArgb(255, $rgb[0], $rgb[1], $rgb[2]))
            $g.FillRectangle($brush, [int]($off + $x * $cell), [int]($off + $y * $cell), [int]$cell, [int]$cell)
        }
    }
    $g.Dispose()
    $stream = New-Object IO.MemoryStream
    $bmp.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
    , $stream.ToArray()
}

[IO.File]::WriteAllBytes("$PSScriptRoot\icon.png", (render 256))
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$images = @($sizes | ForEach-Object { , (render $_) })
$out = New-Object IO.MemoryStream
$writer = New-Object IO.BinaryWriter($out)
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $side = [byte]($sizes[$i] % 256)
    $writer.Write($side); $writer.Write($side); $writer.Write([byte]0); $writer.Write([byte]0)
    $writer.Write([uint16]1); $writer.Write([uint16]32)
    $writer.Write([uint32]$images[$i].Length); $writer.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($image in $images) { $writer.Write([byte[]]$image) }
[IO.File]::WriteAllBytes("$PSScriptRoot\icon.ico", $out.ToArray())
