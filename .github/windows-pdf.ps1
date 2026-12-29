param([switch]$Package)

$ErrorActionPreference = 'Stop'
$version = '1.28.5'
$expected = '13476a53e84f5527983158acb6442c7853b3cdc022f3b24880780dcfba1fcc99'
$name = "mupdf-$version-windows"
$url = "https://github.com/ArtifexSoftware/mupdf-downloads/releases/download/$version/$name.zip"
$archive = Join-Path $env:RUNNER_TEMP "$name.zip"

Invoke-WebRequest $url -OutFile $archive -UseBasicParsing
if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $expected) {
    throw 'MuPDF archive checksum mismatch'
}

Expand-Archive $archive -DestinationPath $env:RUNNER_TEMP
$tools = Join-Path $env:RUNNER_TEMP $name
if (!$Package) {
    $tools >> $env:GITHUB_PATH
    return
}

# cargo-dist includes apply to every target in a build. Only stage them in
# the Windows release job's disposable checkout, before it builds the ZIP.
$stage = New-Item -ItemType Directory -Path 'target/windows-pdf' -Force
Copy-Item "$tools/mutool.exe" $stage
Copy-Item "$tools/COPYING.txt" "$stage/MuPDF-COPYING.txt"
Add-Content -Path Cargo.toml -Encoding utf8 -Value @'

[package.metadata.dist]
auto-includes = false
include = [
    "LICENSE",
    "target/windows-pdf/mutool.exe",
    "target/windows-pdf/MuPDF-COPYING.txt",
]
'@
