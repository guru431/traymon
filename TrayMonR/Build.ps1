param([switch]$WithProvider, [switch]$Installer, [string]$InnoCompiler, [Parameter(DontShow)][string]$PayloadDirectory)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($Installer) {
    & (Join-Path $root 'installer\Build.ps1') -Edition TrayMonR -InnoCompiler $InnoCompiler
    return
}

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
$package = if ($WithProvider) { 'portable' } else { 'native' }
$out = if ($PayloadDirectory) { $PayloadDirectory } else { Join-Path $root "out\TrayMonR\$package" }
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
cargo build --manifest-path $manifest --target-dir $target --release --locked
if ($LASTEXITCODE) { throw 'TrayMonR build failed.' }

# Add the same application icon on GNU and MSVC, without requiring windres or rc.exe.
if (-not ('TrayMonIcon' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class TrayMonIcon {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr BeginUpdateResource(string file, bool deleteExisting);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool UpdateResource(IntPtr h, IntPtr type, IntPtr id, ushort lang, byte[] bytes, int size);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool EndUpdateResource(IntPtr h, bool discard);
    public static void Set(string file, string icon) {
        byte[] source = File.ReadAllBytes(icon);
        int count = BitConverter.ToUInt16(source, 4);
        byte[] group = new byte[6 + count*14];
        Array.Copy(source, group, 6);
        IntPtr h = BeginUpdateResource(file, false);
        if (h == IntPtr.Zero) throw new Win32Exception();
        bool failed = true;
        try {
            for (int i=0; i<count; i++) {
                int start = 6 + i*16;
                byte[] image = new byte[BitConverter.ToInt32(source,start+8)];
                Array.Copy(source,BitConverter.ToInt32(source,start+12),image,0,image.Length);
                Array.Copy(source,start,group,6+i*14,12);
                Array.Copy(BitConverter.GetBytes((ushort)(i+1)),0,group,18+i*14,2);
                if (!UpdateResource(h,(IntPtr)3,(IntPtr)(i+1),0,image,image.Length)) throw new Win32Exception();
            }
            if (!UpdateResource(h,(IntPtr)14,(IntPtr)1,0,group,group.Length)) throw new Win32Exception();
            failed=false;
        } finally {
            if (!EndUpdateResource(h,failed)) throw new Win32Exception();
        }
    }
}
'@
}

[void][IO.Directory]::CreateDirectory($out)
$exe = Join-Path $out 'TrayMonR.exe'
Copy-Item -LiteralPath (Join-Path $target 'release\TrayMonR.exe') -Destination $exe
[TrayMonIcon]::Set($exe, (Join-Path $root 'shared\TrayMon.ico'))
Copy-Item -LiteralPath (Join-Path $root 'shared\TrayMon.schema.json'), (Join-Path $root 'LICENSE') -Destination $out
$project = Join-Path $PSScriptRoot 'provider\TrayMonR.Provider.csproj'
if ($PayloadDirectory) {
    dotnet publish $project -c Release -r win-x64 --self-contained true --disable-build-servers `
        -p:TrayMonInstaller=true -p:UseAppHost=true `
        --artifacts-path (Join-Path (Split-Path -Parent $out) 'dotnet') -o $out
    if ($LASTEXITCODE) { throw 'Self-contained provider build failed.' }
    return
}

$files = @($exe, (Join-Path $out 'TrayMon.schema.json'), (Join-Path $out 'LICENSE'))
if ($WithProvider) {
    $stage = Join-Path $target 'provider'
    dotnet publish $project -c Release -r win-x64 --self-contained false -o $stage
    if ($LASTEXITCODE) { throw 'Provider build failed' }
    $dependencies = Get-ChildItem -LiteralPath $stage -File | Where-Object {
        $_.Extension -eq '.dll' -or $_.Name -in 'TrayMonR.Provider.runtimeconfig.json','TrayMonR.Provider.deps.json'
    }
    foreach ($dependency in $dependencies) {
        Copy-Item -LiteralPath $dependency.FullName -Destination $out
        $files += Join-Path $out $dependency.Name
    }
}
# Package only build products, even if the user has already run this copy.
Compress-Archive -LiteralPath $files -DestinationPath "$out.zip" -Force
Write-Output $exe
