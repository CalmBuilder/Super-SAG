#Requires -Version 5.1
#Requires -RunAsAdministrator

param(
    [Parameter(Mandatory=$true)][string]$ListenAddress,
    [Parameter(Mandatory=$true)][string]$ClientAddress,
    [Parameter(Mandatory=$true)][string]$AuthorizedPublicKey,
    [ValidateRange(1024,65535)][int]$Port = 22169,
    [ValidateRange(5,90)][int]$Minutes = 45,
    [uri]$PortableArchiveUri,
    [ValidatePattern('^[A-Fa-f0-9]{64}$')][string]$PortableArchiveSha256
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

foreach ($address in @($ListenAddress,$ClientAddress)) {
    if ([Net.IPAddress]::Parse($address).AddressFamily -ne [Net.Sockets.AddressFamily]::InterNetwork) {
        throw 'Both addresses must be IPv4 addresses.'
    }
}
if ($AuthorizedPublicKey -cnotmatch '^ssh-ed25519 [A-Za-z0-9+/]+={0,2}( [^\r\n]+)?$') {
    throw 'Supply one ssh-ed25519 public key.'
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run in administrator PowerShell.' }
if (-not (Get-NetIPAddress -AddressFamily IPv4 -IPAddress $listenAddress -ErrorAction SilentlyContinue)) { throw "This host does not own $listenAddress." }
if (Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue) { throw "Port $port already has a listener." }
$user = $identity.Name.Split('\')[-1].ToLowerInvariant()
if ($user -notmatch '^[a-z0-9_.-]+$' -or -not (Get-LocalUser -Name $user -ErrorAction SilentlyContinue)) {
    throw 'Run as the local administrator account that will accept the SSH login.'
}

$name = 'SuperSAG-Audit-SSH-' + [Guid]::NewGuid().ToString('N')
$root = Join-Path $env:ProgramData $name
$addedFirewall = $false
$addedTask = $false
$createdRoot = $false
try {
    New-Item -ItemType Directory -Path $root -ErrorAction Stop | Out-Null
    $createdRoot = $true
    & icacls.exe $root '/inheritance:r' '/grant:r' '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not restrict access to the isolated configuration.' }

    $bin = Join-Path $env:WINDIR 'System32\OpenSSH'
    if (-not ((Test-Path (Join-Path $bin 'sshd.exe')) -and (Test-Path (Join-Path $bin 'ssh-keygen.exe')))) {
        if (!$PortableArchiveUri -or !$PortableArchiveSha256 -or $PortableArchiveUri.Scheme -notin @('http','https')) {
            throw 'OpenSSH Server is missing. Supply the verified Microsoft OpenSSH-Win64 archive URL and SHA-256.'
        }
        $zip = Join-Path $root 'OpenSSH-Win64.zip'
        Invoke-WebRequest -UseBasicParsing -TimeoutSec 90 -Uri $PortableArchiveUri -OutFile $zip
        if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $PortableArchiveSha256) { throw 'Microsoft OpenSSH archive checksum mismatch.' }
        Expand-Archive -LiteralPath $zip -DestinationPath $root
        $bin = Join-Path $root 'OpenSSH-Win64'
        # Let the low-privilege connection worker traverse the directory and run its binary.
        # Keep the parent grant non-inheritable so generated keys stay private.
        & icacls.exe $root '/grant' '*S-1-5-11:(RX)' | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'Could not set traverse permission on the temporary directory.' }
        & icacls.exe $bin '/grant' '*S-1-5-11:(OI)(CI)(RX)' '/T' | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'Could not set read and execute permissions on portable OpenSSH.' }
    }
    $sshd = Join-Path $bin 'sshd.exe'
    $keygen = Join-Path $bin 'ssh-keygen.exe'
    $hostKey = Join-Path $root 'host_ed25519'
    $authorized = Join-Path $root 'authorized_keys'
    $config = Join-Path $root 'sshd_config'
    $log = Join-Path $root 'sshd.log'
    $stopFile = Join-Path $root 'stop'
    $generated = Start-Process -FilePath $keygen -ArgumentList ('-q -t ed25519 -N "" -f "{0}"' -f $hostKey) -Wait -PassThru -NoNewWindow
    if ($generated.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $hostKey)) { throw 'Could not generate the temporary host key.' }
    Set-Content -LiteralPath $authorized -Value ('from="' + $clientAddress + '",restrict ' + $AuthorizedPublicKey) -Encoding Ascii

    # The SYSTEM listener must see only trusted principals on both key files.
    $systemSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
    $adminsSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
    foreach ($file in @($hostKey,$authorized)) {
        $acl = [Security.AccessControl.FileSecurity]::new()
        $acl.SetAccessRuleProtection($true,$false)
        $acl.SetOwner($adminsSid)
        foreach ($sid in @($systemSid,$adminsSid)) {
            $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($sid,'FullControl','Allow'))
        }
        Set-Acl -LiteralPath $file -AclObject $acl
    }

    $keyPath = $hostKey.Replace('\','/')
    $authPath = $authorized.Replace('\','/')
    @"
Port $port
AddressFamily inet
ListenAddress $listenAddress
HostKey "$keyPath"
AuthorizedKeysFile "$authPath"
AllowUsers $user
AuthenticationMethods publickey
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
AllowAgentForwarding no
AllowTcpForwarding no
PermitTTY no
PermitTunnel no
LogLevel VERBOSE
"@ | Set-Content -LiteralPath $config -Encoding Ascii
    & $sshd -t -f $config
    if ($LASTEXITCODE -ne 0) { throw 'OpenSSH rejected the temporary configuration.' }

    $firewall = @{Name=$name;DisplayName=$name;Action='Allow';Direction='Inbound';Protocol='TCP';
        LocalAddress=$listenAddress;LocalPort=$port;RemoteAddress=$clientAddress;Program=$sshd}
    New-NetFirewallRule @firewall | Out-Null
    $addedFirewall = $true
    $action = New-ScheduledTaskAction -Execute $sshd -Argument ('-D -f "{0}" -E "{1}"' -f $config,$log) -WorkingDirectory $bin
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes $Minutes) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName $name -Action $action -Settings $settings -User 'SYSTEM' -RunLevel Highest | Out-Null
    $addedTask = $true
    Start-ScheduledTask -TaskName $name
    $deadline = (Get-Date).AddSeconds(25)
    do {
        $listener = Get-NetTCPConnection -LocalAddress $listenAddress -LocalPort $port -State Listen -ErrorAction SilentlyContinue
        if ($listener) { break }
        Start-Sleep -Milliseconds 500
    } while ((Get-Date) -lt $deadline)
    if (-not $listener) {
        if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Tail 12 }
        throw 'Temporary OpenSSH failed to listen.'
    }
    Write-Output ("READY {0}@{1}:{2}" -f $user,$listenAddress,$port)
    Write-Output "WINDOWS SESSION $name"
    Write-Output "HOST KEY FINGERPRINT $(& $keygen -lf ($hostKey + '.pub'))"
    Write-Output "Keep this window open. SSH will close after $Minutes minutes or when the audit finishes."
    $end = (Get-Date).AddMinutes($Minutes)
    while ((Get-Date) -lt $end -and -not (Test-Path -LiteralPath $stopFile)) { Start-Sleep -Seconds 2 }
} finally {
    if ($addedTask) {
        Stop-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue
    }
    if ($addedFirewall) { Remove-NetFirewallRule -Name $name -ErrorAction SilentlyContinue }
    if ($createdRoot) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
    Write-Output "CLEANED $name"
}
