Add-Type -AssemblyName System.Drawing
$src = [Drawing.Image]::FromFile((Resolve-Path -LiteralPath "$PSScriptRoot/../app/src-tauri/icons/icon.png").Path)
try {
    $sizes = @{mdpi=48; hdpi=72; xhdpi=96; xxhdpi=144; xxxhdpi=192}
    foreach ($density in $sizes.Keys) {
        $dir = "$PSScriptRoot/app/src/main/res/mipmap-$density"
        [void][IO.Directory]::CreateDirectory($dir)
        $n = $sizes[$density]
        $bitmap = [Drawing.Bitmap]::new($n, $n)
        $g = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $g.InterpolationMode = 'HighQualityBicubic'
            $g.PixelOffsetMode = 'HighQuality'
            $g.DrawImage($src, 0, 0, $n, $n)
            $bitmap.Save("$dir/ic_launcher.png", [Drawing.Imaging.ImageFormat]::Png)
            $bitmap.Save("$dir/ic_launcher_round.png", [Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $g.Dispose()
            $bitmap.Dispose()
        }
    }
    $art = "$PSScriptRoot/app/src/main/res/mipmap-nodpi"
    [void][IO.Directory]::CreateDirectory($art)
    $src.Save("$art/launcher_art.png", [Drawing.Imaging.ImageFormat]::Png)
} finally {
    $src.Dispose()
}
