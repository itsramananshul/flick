# Rasterize the supplied cubic path with rounded joins, once for each taskbar size.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
[xml]$mark = Get-Content -Raw -LiteralPath "$PSScriptRoot\..\..\..\..\brand\flick-mark.svg"
$numbers = [regex]::Matches($mark.svg.path.d, '\d+') | ForEach-Object { [int]$_.Value }
$path = [Drawing.Drawing2D.GraphicsPath]::new()
$points = for ($i=0; $i -lt $numbers.Count; $i+=2) {
    [Drawing.PointF]::new($numbers[$i], $numbers[$i+1])
}
$path.AddBeziers([Drawing.PointF[]]$points)
$path.CloseFigure()
foreach ($variant in 'flick','pointer','strip') {
    $color = if ($variant -eq 'flick') { [Drawing.Color]::Black } elseif ($variant -eq 'strip') { [Drawing.Color]::White } else { [Drawing.ColorTranslator]::FromHtml('#0B0B0C') }
    $pen = [Drawing.Pen]::new($color, [float]$mark.svg.path.'stroke-width')
    $pen.LineJoin = 'Round'
    $brush = [Drawing.SolidBrush]::new($color)
    $sizes = @(16,20,24,32,40,48,64,128)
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
            if ($variant -eq 'flick') { $g.Clear([Drawing.Color]::White) }
            $g.ScaleTransform($size/100, $size/100)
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
            $file.Write([byte]$size)
            $file.Write([byte]$size)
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
