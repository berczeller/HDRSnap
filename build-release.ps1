# Build dist\HDRSnap-<version>-portable.zip with Rust (MSVC).
# ffmpeg.exe is taken from vendor\ffmpeg\ (downloaded and checked on first run).

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$FfmpegUrl = "https://github.com/GyanD/codexffmpeg/releases/download/7.1.1/ffmpeg-7.1.1-essentials_build.zip"
$FfmpegSha256 = "04861d3339c5ebe38b56c19a15cf2c0cc97f5de4fa8910e4d47e5e6404e4a2d4"

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Write-Host "HDRSnap $version"

# --- ffmpeg ---------------------------------------------------------------
$ff = "vendor\ffmpeg\ffmpeg.exe"
if (-not (Test-Path $ff)) {
    $tmp = Join-Path $env:TEMP "hdrsnap-ffmpeg-$([guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    Write-Host "Downloading $FfmpegUrl"
    Invoke-WebRequest $FfmpegUrl -OutFile "$tmp\ff.zip"
    $hash = (Get-FileHash "$tmp\ff.zip" -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $FfmpegSha256) { throw "ffmpeg download hash mismatch: $hash" }
    Expand-Archive "$tmp\ff.zip" "$tmp\x"
    New-Item -ItemType Directory -Force vendor\ffmpeg | Out-Null
    Copy-Item (Get-ChildItem "$tmp\x\*\bin\ffmpeg.exe").FullName $ff
    Remove-Item -Recurse -Force $tmp
}

# --- build + tests --------------------------------------------------------
cargo test --locked --all-targets
if ($LASTEXITCODE) { throw "tests failed" }
cargo build --release --locked
if ($LASTEXITCODE) { throw "build failed" }

# Package only app files. Never pick up settings or recordings from a local run.
$files = @("target\release\HDRSnap.exe", $ff, "README.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "FFMPEG-LICENSE.txt")
$dist = New-Item -ItemType Directory -Force -Path "$PSScriptRoot\dist"
$name = "HDRSnap-$version"
$output = Join-Path $dist.FullName "$name-portable.zip"
$pending = Join-Path $dist.FullName "$name-$([guid]::NewGuid()).tmp"
$archive = [IO.Compression.ZipFile]::Open($pending, [IO.Compression.ZipArchiveMode]::Create)
try {
    try {
        foreach ($path in $files) {
            $file = Get-Item -LiteralPath $path
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, "$name/$($file.Name)") | Out-Null
        }
    } finally {
        $archive.Dispose()
    }
    if (Test-Path -LiteralPath $output) {
        $backup = Join-Path $PSScriptRoot "target\$name-previous-$([guid]::NewGuid()).zip"
        [IO.File]::Replace($pending, $output, $backup)
        Write-Host "Previous build saved to $backup"
    } else {
        [IO.File]::Move($pending, $output)
    }
} finally {
    if (Test-Path -LiteralPath $pending) { Remove-Item -LiteralPath $pending }
}
Get-Item -LiteralPath $output | ForEach-Object { "{0,-36} {1,8:N1} MB" -f $_.Name, ($_.Length / 1MB) }
