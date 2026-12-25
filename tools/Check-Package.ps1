param(
    [Parameter(Mandatory)][string[]]$Paths,
    [Parameter(Mandatory)][ValidateSet('TrayMonR','TrayMonN')][string]$Edition,
    [switch]$WithProvider,
    [switch]$Installer
)
$ErrorActionPreference = 'Stop'
$required = @("$Edition.exe", 'TrayMon.schema.json', 'LICENSE')
if ($WithProvider -or $Installer) {
    $assembly = if ($Edition -eq 'TrayMonR') { 'TrayMonR.Provider' } else { 'TrayMonN' }
    $required += @("$assembly.dll", "$assembly.runtimeconfig.json", "$assembly.deps.json", 'LibreHardwareMonitorLib.dll')
    if ($Installer) {
        $required += @("$assembly.exe", 'coreclr.dll', 'ChooseSensorsOnFirstRun', 'DotNet-LICENSE.txt', 'DotNet-THIRD-PARTY-NOTICES.txt')
    }
}
foreach ($name in $required) {
    if ($Paths -notcontains $name) { throw "Missing package file: $name" }
}
foreach ($name in $Paths) {
    if ($name -match '(?i)(^|[\\/])(runtimes[\\/]|TrayMon\.(json|csv)(\.|$)|smartctl\.exe$|drivedb\.h$)|\.pdb$' -or
        (!$Installer -and $name -eq 'ChooseSensorsOnFirstRun')) {
        throw "Unexpected package file: $name"
    }
}
