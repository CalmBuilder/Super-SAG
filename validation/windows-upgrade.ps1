param([Parameter(Mandatory=$true)][string]$Candidate, [Parameter(Mandatory=$true)][string]$SourceSha, [Parameter(Mandatory=$true)][string]$Product)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$root=Join-Path $env:RUNNER_TEMP ('supersag-upgrade-'+[guid]::NewGuid().ToString('N'))
$data=Join-Path $root 'data'
$install=Join-Path $root 'install'
$evidence=Join-Path $env:GITHUB_WORKSPACE ('evidence/windows-'+$Product)
New-Item -ItemType Directory -Path $data,$evidence -Force | Out-Null
$env:SAG_DATA_DIR=$data; $env:SAG_DESKTOP_DATA_DIR=$data
$env:WEBVIEW2_USER_DATA_FOLDER=Join-Path $root 'webview'
$env:SAG_TEST_SOURCE_ROOT=$env:GITHUB_WORKSPACE
[IO.File]::WriteAllText((Join-Path $data 'cli-initialized'),'1')
$process=$null
$old=Join-Path $root 'Super-SAG-0.1.4-Windows-x64-setup.exe'
$new=Join-Path $Candidate 'Super-SAG-0.1.5-Windows-x64-setup.exe'
$cli=Join-Path $install 'bin\sag.exe'
$desktop=Join-Path $install 'sag-desktop.exe'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NativeUpgradeWindow {
    [DllImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsWindowVisible(IntPtr hwnd);
}
'@
function Start-Desktop([string]$label) {
  $script:process=Start-Process -FilePath $desktop -WorkingDirectory $install -PassThru -RedirectStandardOutput (Join-Path $evidence "$label.stdout.log") -RedirectStandardError (Join-Path $evidence "$label.stderr.log")
  $deadline=[DateTime]::UtcNow.AddSeconds(60)
  do {
    $script:process.Refresh()
    if ($script:process.HasExited) {throw "$label desktop exited during startup: $($script:process.ExitCode)"}
    $handle=$script:process.MainWindowHandle
    if ($handle -ne [IntPtr]::Zero -and [NativeUpgradeWindow]::IsWindowVisible($handle) -and (Test-Path -LiteralPath (Join-Path $data 'sag-service.json'))) { return }
    Start-Sleep -Milliseconds 250
  } while ([DateTime]::UtcNow -lt $deadline)
  throw "$label desktop window or service did not become ready"
}
function Stop-Desktop {
  if ($script:process) { $script:process.Refresh(); if (-not $script:process.HasExited) {Stop-Process -Id $script:process.Id -Force}; $script:process=$null }
  if (Test-Path -LiteralPath $cli) { & $cli service stop 2>&1 | Out-Null }
}
function Install-Exe([string]$path) {
  $p=Start-Process -FilePath $path -ArgumentList "/S /NS /D=$install" -PassThru
  if (-not $p.WaitForExit(120000) -or $p.ExitCode -ne 0) { throw "Installer failed: $path" }
  if (-not ((Test-Path -LiteralPath $cli) -and (Test-Path -LiteralPath $desktop))) {throw 'Expected desktop and CLI missing'}
}
try {
  $meta=Get-Content -LiteralPath (Join-Path $Candidate 'metadata.json') -Raw | ConvertFrom-Json
  if ($meta.commit -ne $SourceSha -or $meta.version -ne '0.1.5' -or $meta.platform -ne 'windows') {throw 'Candidate metadata mismatch'}
  $newHash=(Get-FileHash -LiteralPath $new -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($newHash -ne $meta.files.'Super-SAG-0.1.5-Windows-x64-setup.exe') {throw 'Candidate installer SHA256 mismatch'}
  & gh release download v0.1.4 --repo CalmBuilder/Super-SAG --pattern 'Super-SAG-0.1.4-Windows-x64-setup.exe' --dir $root
  if ($LASTEXITCODE -ne 0) {throw 'Previous installer download failed'}
  if ((Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash -ne '86F6BF228E4829D5B6429BC2464D599C52335132B2C66F5ADC7B0EA2AECDF375') {throw 'Previous installer SHA256 mismatch'}
  Install-Exe $old
  if ((& $cli --version).Trim() -ne 'super-sag 0.1.4') {throw 'Previous CLI version mismatch'}
  Start-Desktop 'before'
  & python (Join-Path $env:GITHUB_WORKSPACE 'validation/native-upgrade-probe.py') before --cli $cli --root $root | Tee-Object -FilePath (Join-Path $evidence 'before.json')
  if ($LASTEXITCODE -ne 0) {throw 'Previous-version data setup failed'}
  Stop-Desktop
  Install-Exe $new
  if ((& $cli --version).Trim() -ne 'super-sag 0.1.5') {throw 'Candidate CLI version mismatch'}
  Start-Desktop 'after'
  & python (Join-Path $env:GITHUB_WORKSPACE 'validation/native-upgrade-probe.py') after --cli $cli --root $root | Tee-Object -FilePath (Join-Path $evidence 'after.json')
  if ($LASTEXITCODE -ne 0) {throw 'Post-upgrade data validation failed'}
  @{product=$Product;source_commit=$SourceSha;old_installer_sha256='86f6bf228e4829d5b6429bc2464d599c52335132b2c66f5adc7b0ea2aecdf375';new_installer_sha256=$newHash;windows_visible_before=$true;windows_visible_after=$true;data_preserved=$true} | ConvertTo-Json | Set-Content -Encoding UTF8 (Join-Path $evidence 'result.json')
  Write-Host 'PASS Windows native install, visible desktop and in-place upgrade'
} finally {
  Stop-Desktop
  Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
