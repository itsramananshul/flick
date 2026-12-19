# Rasterize the supplied cubic path with rounded joins, once for each taskbar size.
param([ValidateSet('flick','pointer','strip')][string[]]$Variants = @('flick','pointer','strip'))
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
[xml]$mark = Get-Content -Raw -LiteralPath "$PSScriptRoot\..\..\..\..\assets\flick-mark.svg"
$numbers = [regex]::Matches($mark.svg.path.d, '\d+') | ForEach-Object { [int]$_.Value }
$path = [Drawing.Drawing2D.GraphicsPath]::new()
$points = for ($i=0; $i -lt $numbers.Count; $i+=2) {
    [Drawing.PointF]::new($numbers[$i], $numbers[$i+1])
}
$path.AddBeziers([Drawing.PointF[]]$points)
$path.CloseFigure()
foreach ($variant in $Variants) {
    $color = if ($variant -eq 'flick') { [Drawing.Color]::Black } elseif ($variant -eq 'strip') { [Drawing.Color]::White } else { [Drawing.ColorTranslator]::FromHtml('#0B0B0C') }
    $pen = [Drawing.Pen]::new($color, [float]$mark.svg.path.'stroke-width')
    $pen.LineJoin = 'Round'
    $brush = [Drawing.SolidBrush]::new($color)
    $sizes = @(16,20,24,32,40,48,64,128)
    if ($variant -eq 'flick') { $sizes += 256 }
    $file = [IO.BinaryWriter]::new([IO.File]::Create("$PSScriptRoot\$variant.ico"))
    try {
        $file.Write([uint16]0)
        $file.Write([uint16]1)
        $file.Write([uint16]$sizes.Count)
        $offset = 6 + 16*$sizes.Count
        $images = foreach ($size in $sizes) {
            $bitmap = [Drawing.Bitmap]::new($size, $size)
            $g = [Drawing.Graphics]::FromImage($bitmap)
            $g.SmoothingMode = 'AntiAlias'
            if ($variant -eq 'flick') {
                # Work in pixel edges. Keep the tile flush at small sizes.
                $g.PixelOffsetMode = 'Half'
                $g.Clear([Drawing.Color]::Transparent)
                $m = if ($size -le 24) { 0 } else { [Math]::Round($size * .04) }
                $side = $size - 2*$m
                $d = .45*$side
                $far = $size - $m - $d
                $tile = [Drawing.Drawing2D.GraphicsPath]::new()
                $tile.AddArc([float]$m, [float]$m, $d, $d, 180, 90)
                $tile.AddArc([float]$far, [float]$m, $d, $d, 270, 90)
                $tile.AddArc([float]$far, [float]$far, $d, $d, 0, 90)
                $tile.AddArc([float]$m, [float]$far, $d, $d, 90, 90)
                $tile.CloseFigure()
                $g.FillPath([Drawing.Brushes]::White, $tile)
                $tile.Dispose()
                # Centre the supplied mark (bounds 21..85, 11..91).
                $scale = ($side - .11*$size)/100
                $g.TranslateTransform($size/2 - 53*$scale, $size/2 - 51*$scale)
                $g.ScaleTransform($scale, $scale)
            } else {
                $g.ScaleTransform($size/100, $size/100)
            }
            if ($variant -eq 'pointer') {
                $g.TranslateTransform(0,4)
                foreach ($radius in 20,16,12) {
                    $shadow = [Drawing.Pen]::new([Drawing.Color]::FromArgb(28,0,0,0),[float]$radius)
                    $shadow.LineJoin = 'Round'
                    $g.DrawPath($shadow,$path)
                    $shadow.Dispose()
                }
                $g.TranslateTransform(0,-4)
                $outline = [Drawing.Pen]::new([Drawing.Color]::White,11)
                $outline.LineJoin = 'Round'
                $g.DrawPath($outline,$path)
                $outline.Dispose()
            }
            $g.FillPath($brush,$path)
            $g.DrawPath($pen,$path)
            $stream = [IO.MemoryStream]::new()
            $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
            $file.Write([byte]($size % 256))
            $file.Write([byte]($size % 256))
            $file.Write([uint16]0)
            $file.Write([uint16]1)
            $file.Write([uint16]32)
            $file.Write([int]$stream.Length)
            $file.Write([int]$offset)
            $offset += $stream.Length
            ,$stream.ToArray()
            $stream.Dispose()
            $g.Dispose()
            $bitmap.Dispose()
        }
        foreach ($image in $images) { $file.Write([byte[]]$image) }
    } finally {
        $file.Dispose()
        $pen.Dispose()
        $brush.Dispose()
    }
}
$path.Dispose()
