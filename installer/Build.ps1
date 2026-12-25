param(
    [Parameter(Mandatory)][ValidateSet('TrayMonR','TrayMonN')][string]$Edition,
    [string]$InnoCompiler
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $InnoCompiler) {
    $InnoCompiler = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
    if (-not $InnoCompiler) {
        $InnoCompiler = @(
            "${env:ProgramFiles}\Inno Setup 7\ISCC.exe"
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
        ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    }
}
if (-not $InnoCompiler -or -not (Test-Path -LiteralPath $InnoCompiler -PathType Leaf)) {
    throw 'Inno Setup 6.7.4 or newer is required. Pass the path to ISCC.exe with -InnoCompiler.'
}
$InnoCompiler = (Resolve-Path -LiteralPath $InnoCompiler).ProviderPath
. (Join-Path $PSScriptRoot 'Artwork.ps1')

$scratch = Get-Item -LiteralPath ([IO.Directory]::CreateDirectory((Join-Path $root '.tmp')).FullName)
if ($scratch.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'The .tmp folder must be a regular directory.' }
$stage = Join-Path $scratch.FullName ("setup-$Edition-" + [guid]::NewGuid().ToString('N'))
New-Item -Path $stage -ItemType Directory | Out-Null
$oldTemp = $env:TEMP
$oldTmp = $env:TMP
try {
    $env:TEMP = $env:TMP = $stage
    $payload = Join-Path $stage 'payload'
    if ($Edition -eq 'TrayMonR') {
        $metadata = cargo metadata --manifest-path (Join-Path $root 'TrayMonR\Cargo.toml') --locked --no-deps --format-version 1
        if ($LASTEXITCODE) { throw 'Could not read the TrayMonR package version.' }
        $version = ($metadata | ConvertFrom-Json).packages[0].version
        $appId = 'AE8977DC-3F87-4E5D-9FD5-D4F28D25CCBD'
        & (Join-Path $root 'TrayMonR\Build.ps1') -PayloadDirectory $payload
    } else {
        $project = Join-Path $root 'TrayMonN\TrayMonN.csproj'
        dotnet publish $project -c Release -r win-x64 --self-contained true --disable-build-servers `
            -p:TrayMonInstaller=true --artifacts-path (Join-Path $stage 'dotnet') -o $payload
        if ($LASTEXITCODE) { throw 'TrayMonN publish failed.' }
        $version = (Get-Item -LiteralPath (Join-Path $payload 'TrayMonN.exe')).VersionInfo.ProductVersion.Split('+')[0]
        $appId = 'D3F592D8-0C43-4B70-A466-B2AEB4A0FC87'
    }
    if ($version -notmatch '^\d+\.\d+\.\d+(\.\d+)?$') { throw "Unexpected version for $Edition" }
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $payload -Force
    New-Item -Path (Join-Path $payload 'ChooseSensorsOnFirstRun') -ItemType File | Out-Null
    $names = Get-ChildItem -LiteralPath $payload -Recurse -File | ForEach-Object { $_.FullName.Substring($payload.Length+1) }
    & (Join-Path $root 'tools\Check-Package.ps1') -Edition $Edition -Paths $names -Installer
    New-SetupArtwork $stage $Edition
    $setupName = "$Edition-$version-Setup-x64.exe"
    & $InnoCompiler /Q "/O$stage" "/DProductName=$Edition" "/DProductId=$appId" "/DAppVersion=$version" `
        "/DPayload=$payload" "/DArtwork=$stage" (Join-Path $PSScriptRoot 'TrayMon.iss')
    if ($LASTEXITCODE) { throw 'Installer build failed.' }
    $destination = [IO.Directory]::CreateDirectory((Join-Path $root "out\$Edition")).FullName
    Move-Item -LiteralPath (Join-Path $stage $setupName) -Destination (Join-Path $destination $setupName) -Force
    Write-Output (Join-Path $destination $setupName)
} finally {
    $env:TEMP = $oldTemp
    $env:TMP = $oldTmp
    $created = Get-Item -LiteralPath $stage -Force
    if ($created.Parent.FullName -ne $scratch.FullName -or
        ($created.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-ChildItem -LiteralPath $stage -Recurse -Force | Where-Object {
            $_.Attributes -band [IO.FileAttributes]::ReparsePoint
        })) { throw "Unexpected path in staging folder $stage" }
    Remove-Item -LiteralPath $stage -Recurse -Force
}
