Add-Type -AssemblyName System.Drawing

function New-SetupArtwork([string]$Folder, [string]$Edition) {
    $colors = if ($Edition -eq 'TrayMonR') { '#11152D', '#33306A', '#B7AAFF' } else { '#10212C', '#1C4957', '#80E1CC' }
    $start = [Drawing.ColorTranslator]::FromHtml($colors[0])
    $end = [Drawing.ColorTranslator]::FromHtml($colors[1])
    $accent = [Drawing.ColorTranslator]::FromHtml($colors[2])
    foreach ($name in 'banner', 'mark') {
        $width = if ($name -eq 'banner') { 492 } else { 192 }
        $height = if ($name -eq 'banner') { 942 } else { 192 }
        $bitmap = [Drawing.Bitmap]::new($width, $height)
        $drawing = [Drawing.Graphics]::FromImage($bitmap)
        $bounds = [Drawing.Rectangle]::new(0, 0, $width, $height)
        $background = [Drawing.Drawing2D.LinearGradientBrush]::new($bounds, $start, $end, 65.0)
        $grid = [Drawing.Pen]::new([Drawing.Color]::FromArgb(30, $accent), 1)
        $trace = [Drawing.Pen]::new($accent, 3)
        $point = [Drawing.SolidBrush]::new($accent)
        try {
            $drawing.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
            $drawing.FillRectangle($background, $bounds)
            $middle = [single]($height * 0.5)
            $scale = [single]($width / 192)
            foreach ($line in -2..2) {
                $y = $middle + (18 * $line * $scale)
                $drawing.DrawLine($grid, 18 * $scale, $y, 174 * $scale, $y)
            }
            foreach ($line in 1..7) {
                $x = (18 + $line * 19) * $scale
                $drawing.DrawLine($grid, $x, $middle - (36 * $scale), $x, $middle + (36 * $scale))
            }
            $trace.Width = 2.8 * $scale
            $trace.LineJoin = [Drawing.Drawing2D.LineJoin]::Round
            [Drawing.PointF[]]$plot = @(
                [Drawing.PointF]::new(18 * $scale, $middle + (15 * $scale))
                [Drawing.PointF]::new(49 * $scale, $middle + (15 * $scale))
                [Drawing.PointF]::new(73 * $scale, $middle - (13 * $scale))
                [Drawing.PointF]::new(102 * $scale, $middle + (5 * $scale))
                [Drawing.PointF]::new(136 * $scale, $middle - (26 * $scale))
                [Drawing.PointF]::new(174 * $scale, $middle - (26 * $scale))
            )
            $drawing.DrawLines($trace, $plot)
            $drawing.FillEllipse($point, 170 * $scale, $middle - (30 * $scale), 8 * $scale, 8 * $scale)
            $bitmap.Save((Join-Path $Folder "$name.png"), [Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $point.Dispose()
            $trace.Dispose()
            $grid.Dispose()
            $background.Dispose()
            $drawing.Dispose()
            $bitmap.Dispose()
        }
    }
}
