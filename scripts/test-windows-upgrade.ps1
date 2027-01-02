# Destructive fixture test. Run only in an empty disposable Windows runner profile.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Baseline, [Parameter(Mandatory)][string]$Installer)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or !$env:RUNNER_TEMP) {
    throw 'This test requires a disposable Windows Actions runner.'
}
$baseKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$key = "$baseKey\Super-SAG"
$old = "$baseKey\SAG Wiki"
$previous = 'HKCU:\Software\sag\SAG Wiki'
$programs = [Environment]::GetFolderPath('Programs')
$desktop = [Environment]::GetFolderPath('Desktop')
foreach ($path in @($key,$old,$previous,'HKCU:\Software\supersag\Super-SAG',
    "$programs\Super-SAG.lnk","$programs\SAG Wiki.lnk","$desktop\Super-SAG.lnk","$desktop\SAG Wiki.lnk")) {
    if (Test-Path -LiteralPath $path) { throw "Runner is not clean at $path" }
}
$dir = Join-Path $env:RUNNER_TEMP ("Super SAG test " + [guid]::NewGuid().ToString('N'))
$dest = "$dir\application"
$env:SAG_DATA_DIR = "$dir\data"
$env:SAG_DESKTOP_DATA_DIR = $env:SAG_DATA_DIR
$env:WEBVIEW2_USER_DATA_FOLDER = "$dir\webview"
New-Item -ItemType Directory -Path $dest,$env:SAG_DATA_DIR,"$dir\other" | Out-Null
Set-Content "$env:SAG_DATA_DIR\original.md" 'keep'
$exe = "$dest\super-sag-desktop.exe"
$legacy = "$dest\sag-desktop.exe"
$shell = New-Object -ComObject WScript.Shell
function Invoke-Setup([string]$Package, [bool]$Conflict = $false) {
    Write-Host "Install $(Split-Path -Leaf $Package), conflict expected=$Conflict, caller line $($MyInvocation.ScriptLineNumber)"
    $proc = Start-Process -FilePath $Package -ArgumentList "/S /UPDATE /D=$dest" -PassThru
    if (!$proc.WaitForExit(120000)) { throw 'Install timeout' }
    if ($Conflict -and $proc.ExitCode -ne 2) { throw "Expected directory refusal, got $($proc.ExitCode)" }
    if (!$Conflict -and $proc.ExitCode -ne 0) { throw "Installer failed $($proc.ExitCode)" }
}
function Add-WikiFixture([string]$Folder) {
    New-Item $old -Force | Out-Null
    $values = @{DisplayName='SAG Wiki'; Publisher='sag'; DisplayVersion='0.2.7';
        InstallLocation="`"$Folder`""; UninstallString="`"$Folder\uninstall.exe`""; MainBinaryName='sag-desktop.exe'}
    foreach ($item in $values.GetEnumerator()) { Set-ItemProperty $old $item.Key $item.Value }
    New-Item $previous -Force | Out-Null
    Set-Item $previous $Folder
}
function Confirm-Current {
    $reg = Get-ItemProperty $key
    $pe = (Get-Item $exe).VersionInfo
    if ($pe.ProductName -ne 'Super-SAG' -or $reg.DisplayVersion -ne $pe.ProductVersion -or
        $reg.MainBinaryName -ne 'super-sag-desktop.exe' -or $reg.UninstallString -ne "`"$dest\uninstall.exe`"" -or
        !(Test-Path "$dest\uninstall.exe") -or (Test-Path $legacy) -or (Get-Content "$env:SAG_DATA_DIR\original.md") -ne 'keep') {
        throw 'Program, registration or data mismatch'
    }
}
Set-Content "$dest\other.txt" 'keep'
Invoke-Setup $Installer $true
if ((Get-Content "$dest\other.txt") -ne 'keep' -or (Test-Path $key)) { throw 'Changed unrelated files' }
Remove-Item -LiteralPath "$dest\other.txt"
Invoke-Setup $Baseline
$baselineHash = (Get-FileHash $legacy).Hash
$uninstallerHash = (Get-FileHash "$dest\uninstall.exe").Hash
Add-WikiFixture $dest.ToLowerInvariant()
Set-ItemProperty $old Publisher other
Invoke-Setup $Installer $true
Set-ItemProperty $old Publisher sag
Set-ItemProperty $old UninstallString '"C:\Other\uninstall.exe"'
Invoke-Setup $Installer $true
if ((Get-FileHash $legacy).Hash -ne $baselineHash -or (Get-FileHash "$dest\uninstall.exe").Hash -ne $uninstallerHash) {
    throw 'A refused update changed the installed program'
}
Add-WikiFixture $dest.ToLowerInvariant()
Move-Item $legacy "$dir\saved.exe"
Copy-Item "$env:SystemRoot\System32\where.exe" $legacy
Invoke-Setup $Installer $true
if ((Get-FileHash $legacy).Hash -ne (Get-FileHash "$env:SystemRoot\System32\where.exe").Hash) { throw 'Replaced a foreign executable' }
Move-Item -Force "$dir\saved.exe" $legacy
foreach ($name in 'Super-SAG','SAG Wiki') {
    $link = $shell.CreateShortcut("$programs\$name.lnk")
    $link.TargetPath = $legacy
    $link.Save()
}
$link = $shell.CreateShortcut("$desktop\SAG Wiki.lnk")
$link.TargetPath = "$dir\other\sag-desktop.exe"
$link.Save()
Invoke-Setup $Installer
Confirm-Current
if ((Test-Path $old) -or (Test-Path $previous) -or (Test-Path "$programs\SAG Wiki.lnk") -or
    $shell.CreateShortcut("$programs\Super-SAG.lnk").TargetPath -ne $exe -or !(Test-Path "$desktop\SAG Wiki.lnk")) {
    throw 'Stale or unrelated shortcut/registration was handled incorrectly'
}
Add-WikiFixture "$dir\other"
Set-Content "$dir\other\uninstall.exe" 'keep'
Invoke-Setup $Installer
Confirm-Current
if ((Get-ItemProperty $old).InstallLocation -ne "`"$dir\other`"") { throw 'Changed independent entry' }
# Normal NSIS uninstall runs from a temporary copy. _?= would keep the
# original uninstaller locked in place and would not simulate a clean folder.
$remove = Start-Process "$dest\uninstall.exe" -ArgumentList '/S' -PassThru
if (!$remove.WaitForExit(120000) -or $remove.ExitCode -ne 0) { throw 'Uninstaller failed' }
$deadline = [DateTime]::UtcNow.AddSeconds(90)
while ((Test-Path "$dest\uninstall.exe") -or (Test-Path $key)) {
    if ([DateTime]::UtcNow -ge $deadline) { throw 'Uninstall did not finish' }
    Start-Sleep -Milliseconds 250
}
if ((Test-Path $exe) -or
    !(Test-Path $old) -or (Get-Content "$dir\other\uninstall.exe") -ne 'keep' -or
    (Get-Content "$env:SAG_DATA_DIR\original.md") -ne 'keep') { throw 'Uninstall boundary failed' }
Remove-Item -LiteralPath $old,$previous,"$desktop\SAG Wiki.lnk" -Recurse
Invoke-Setup $Installer
Confirm-Current
Write-Output 'PASS clean install, conflict refusal, in-place migration, shortcuts, repeat upgrade, independent entry and uninstall'
