# Downloads the pinned libmpv build, checks it against the SHA-256 values below and writes
#   vendor/libmpv-2.dll.gz      (gzip of libmpv-2.dll, embedded into foyer.exe by build.rs)
#   vendor/libmpv-2.dll.sha256  (SHA-256 of the uncompressed DLL, checked again when Foyer unpacks it)
# Bump the three values together when moving to a newer build, and update THIRD-PARTY-NOTICES.md.
$ErrorActionPreference = 'Stop'

$Tag        = '20261210'
$Archive    = 'mpv-dev-x86_64-20261210-git-afd386480c.7z'
$ArchiveSha = '9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5'
$DllSha     = '0cdea144d82472c0fa7b74e6184d30cbea123d2bcad9f4f8dec9bded4fccb62a'
$Url        = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/$Tag/$Archive"

$root = Split-Path -Parent $PSScriptRoot
$vendor = Join-Path $root 'vendor'
$work = Join-Path ([System.IO.Path]::GetTempPath()) ("foyer-libmpv-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $vendor, $work | Out-Null

$gz = Join-Path $vendor 'libmpv-2.dll.gz'
$shaFile = Join-Path $vendor 'libmpv-2.dll.sha256'
if ((Test-Path $gz) -and (Test-Path $shaFile) -and ((Get-Content $shaFile -Raw).Trim() -eq $DllSha)) {
    Write-Host "vendor/libmpv-2.dll.gz already present for $DllSha"
    exit 0
}

$arc = Join-Path $work $Archive
Write-Host "Downloading $Url"
Invoke-WebRequest -Uri $Url -OutFile $arc -UseBasicParsing
$got = (Get-FileHash $arc -Algorithm SHA256).Hash.ToLower()
if ($got -ne $ArchiveSha) { throw "Archive SHA-256 mismatch: expected $ArchiveSha, got $got" }

$sevenZip = (Get-Command 7z -ErrorAction SilentlyContinue).Source
if (-not $sevenZip) { $sevenZip = 'C:\Program Files\7-Zip\7z.exe' }
$out = Join-Path $work 'x'
& $sevenZip x -y "-o$out" $arc libmpv-2.dll | Out-Null
if ($LASTEXITCODE -ne 0) { throw "7z failed with exit code $LASTEXITCODE" }
$dll = Join-Path $out 'libmpv-2.dll'
$got = (Get-FileHash $dll -Algorithm SHA256).Hash.ToLower()
if ($got -ne $DllSha) { throw "libmpv-2.dll SHA-256 mismatch: expected $DllSha, got $got" }

$in = [System.IO.File]::OpenRead($dll)
$o = [System.IO.File]::Create($gz)
$z = New-Object System.IO.Compression.GZipStream($o, [System.IO.Compression.CompressionLevel]::Optimal)
$in.CopyTo($z)
$z.Dispose(); $o.Dispose(); $in.Dispose()
Set-Content -Path $shaFile -Value $DllSha -NoNewline
Remove-Item -Recurse -Force $work
Write-Host ("Wrote {0} ({1:N1} MB)" -f $gz, ((Get-Item $gz).Length / 1MB))
