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

$metadata = cargo metadata --manifest-path $manifest --locked --no-deps --format-version 1
if ($LASTEXITCODE) { throw 'Could not read the TrayMonR package version.' }
$version = ($metadata | ConvertFrom-Json).packages[0].version

# Add the same resources on GNU and MSVC, without requiring windres or rc.exe.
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
    static void Align(BinaryWriter w) {
        while ((w.BaseStream.Position & 3) != 0) w.Write((byte)0);
    }
    // Lengths include child blocks. String value lengths count UTF-16 units, binary lengths bytes.
    static void Block(BinaryWriter w, string key, int length, bool text, Action contents) {
        Align(w);
        long start = w.BaseStream.Position;
        w.Write((ushort)0);
        w.Write((ushort)length);
        w.Write((ushort)(text ? 1 : 0));
        w.Write(System.Text.Encoding.Unicode.GetBytes(key + "\0"));
        Align(w);
        contents();
        long end = w.BaseStream.Position;
        w.BaseStream.Position = start;
        w.Write(checked((ushort)(end - start)));
        w.BaseStream.Position = end;
    }
    static void Field(BinaryWriter w, string key, string value) {
        Block(w, key, value.Length+1, true, () => w.Write(System.Text.Encoding.Unicode.GetBytes(value + "\0")));
    }
    static byte[] VersionInfo(string version) {
        Version v = Version.Parse(version);
        int high = (v.Major << 16) | v.Minor, low = (v.Build << 16) | Math.Max(v.Revision, 0);
        using (var buffer = new MemoryStream())
        using (var w = new BinaryWriter(buffer)) {
            Block(w, "VS_VERSION_INFO", 52, false, () => {
                w.Write(0xFEEF04BDu); w.Write(0x10000);
                w.Write(high); w.Write(low); w.Write(high); w.Write(low);
                w.Write(0x3f); w.Write(0); w.Write(0x40004); w.Write(1);
                w.Write(0); w.Write(0); w.Write(0);
                Block(w, "StringFileInfo", 0, true, () => Block(w, "040904B0", 0, true, () => {
                    Field(w, "ProductName", "TrayMonR");
                    Field(w, "FileDescription", "TrayMonR Windows hardware monitor");
                    Field(w, "FileVersion", version);
                    Field(w, "ProductVersion", version);
                    Field(w, "LegalCopyright", "MIT");
                }));
                Block(w, "VarFileInfo", 0, true, () => Block(w, "Translation", 4, false, () => w.Write(0x04B00409)));
            });
            return buffer.ToArray();
        }
    }
    public static void Set(string file, string icon, string version) {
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
            byte[] info = VersionInfo(version);
            if (!UpdateResource(h,(IntPtr)16,(IntPtr)1,0,info,info.Length)) throw new Win32Exception();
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
[TrayMonIcon]::Set($exe, (Join-Path $root 'shared\TrayMon.ico'), $version)
if ([Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion -ne $version) { throw 'Invalid version resource.' }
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
    # A previous publish may still contain dependencies removed from the project.
    $stage = Join-Path $target ('provider-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $stage | Out-Null
    try {
        dotnet publish $project -c Release -r win-x64 --self-contained false -o $stage
        if ($LASTEXITCODE) { throw 'Provider build failed' }
        foreach ($dependency in Get-ChildItem -LiteralPath $stage -File) {
            if ($dependency.Extension -ne '.dll' -and $dependency.Name -notin 'TrayMonR.Provider.runtimeconfig.json','TrayMonR.Provider.deps.json') { continue }
            Copy-Item -LiteralPath $dependency.FullName -Destination $out
            $files += Join-Path $out $dependency.Name
        }
    } finally {
        $created = Get-Item -LiteralPath $stage -Force
        if ($created.Parent.FullName -ne (Get-Item -LiteralPath $target).FullName -or
            ($created.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-ChildItem -LiteralPath $stage -Recurse -Force | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint })) {
            throw "Unexpected path in staging folder $stage"
        }
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
# Package only build products, even if the user has already run this copy.
Compress-Archive -LiteralPath $files -DestinationPath "$out.zip" -Force
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead("$out.zip")
try {
    & (Join-Path $root 'tools\Check-Package.ps1') -Edition TrayMonR -Paths $zip.Entries.FullName -WithProvider:$WithProvider
} finally { $zip.Dispose() }
Write-Output $exe
