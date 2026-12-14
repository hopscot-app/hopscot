param(
    [string]$ZipPath,
    [string]$Tag,
    [switch]$FromSource,
    [switch]$SkipFirewall,
    [switch]$SkipLaunch
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or -not [Environment]::Is64BitProcess) {
    throw 'Run this installer in 64-bit Windows PowerShell.'
}

$repoOwner = 'revanthlol'
$repoName = 'hopscot'
$repoUrl = "https://github.com/$repoOwner/$repoName.git"
$branch = 'input-test-2026-12-07'
$destination = Join-Path $env:LOCALAPPDATA 'Programs\Hopscot'
$scriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { $null }

function Test-IsAdmin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Stop-RunningHopscot {
    $running = Get-Process -Name hopscot -ErrorAction SilentlyContinue
    if ($running) {
        Write-Host 'Stopping running Hopscot instance before updating...'
        $running | Stop-Process -Force
        Start-Sleep -Milliseconds 400
    }
}

function Install-FromSourceBuild {
    $source = Join-Path $env:LOCALAPPDATA 'Hopscot\source'
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    $updatePath = {
        $env:PATH = "$cargoBin;$([Environment]::GetEnvironmentVariable('PATH', 'Machine'));$([Environment]::GetEnvironmentVariable('PATH', 'User'));$env:PATH"
    }
    $installTool = {
        param([string]$Id, [string[]]$Extra = @())
        if (-not (Get-Command winget.exe -ErrorAction SilentlyContinue)) {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            Install-PackageProvider -Name NuGet -Force -Scope CurrentUser | Out-Null
            Install-Module Microsoft.WinGet.Client -Repository PSGallery -Scope CurrentUser -Force
            Import-Module Microsoft.WinGet.Client
            Repair-WinGetPackageManager -Force -Latest
            & $updatePath
        }
        & winget.exe install --id $Id --exact --source winget --accept-package-agreements --accept-source-agreements @Extra
        if ($LASTEXITCODE -ne 0) { throw "Installation of $Id failed." }
        & $updatePath
    }
    & $updatePath
    if (-not (Get-Command git.exe -ErrorAction SilentlyContinue)) { & $installTool 'Git.Git' @('--silent', '--scope', 'user') }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $vs = if (Test-Path $vswhere) { & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath } else { $null }
    if (-not $vs) {
        & $installTool 'Microsoft.VisualStudio.2022.BuildTools' @('--force', '--override', '--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended')
        $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    }
    Import-Module (Join-Path $vs 'Common7\Tools\Microsoft.VisualStudio.DevShell.dll')
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
    if (-not (Get-Command rustup.exe -ErrorAction SilentlyContinue)) { & $installTool 'Rustlang.Rustup' @('--silent') }
    & rustup.exe toolchain install stable-x86_64-pc-windows-msvc --profile minimal | Out-Null
    $env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-msvc'
    if (Test-Path $source) {
        & git -C $source pull --ff-only origin $branch
    } else {
        & git clone --branch $branch --single-branch $repoUrl $source
    }
    if ($LASTEXITCODE -ne 0) { throw 'Source update failed.' }
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $source 'scripts\build-windows.ps1')
    if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
    Stop-RunningHopscot
    New-Item -ItemType Directory -Force -Path $destination | Out-Null
    Copy-Item (Join-Path $source 'dist\windows\*') $destination -Force
    return $true
}

function Install-FromReleaseBinary {
    $tempStage = $null
    try {
        $payloadDir = $null
        if ($scriptDir -and (Test-Path (Join-Path $scriptDir 'hopscot.exe'))) {
            $payloadDir = $scriptDir
        } elseif ($scriptDir -and (Test-Path (Join-Path (Split-Path -Parent $scriptDir) 'hopscot.exe'))) {
            $payloadDir = Split-Path -Parent $scriptDir
        } else {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            $tempStage = Join-Path $env:TEMP ("hopscot-install-" + [Guid]::NewGuid().ToString('N'))
            New-Item -ItemType Directory -Force -Path $tempStage | Out-Null

            if ($ZipPath) {
                if (-not (Test-Path $ZipPath)) { throw "Release zip not found: $ZipPath" }
                $archiveFile = $ZipPath
            } else {
                $apiUrl = if ($Tag) {
                    "https://api.github.com/repos/$repoOwner/$repoName/releases/tags/$Tag"
                } else {
                    "https://api.github.com/repos/$repoOwner/$repoName/releases"
                }
                Write-Host "Checking GitHub Releases for $repoOwner/$repoName..."
                $headers = @{ 'User-Agent' = 'Hopscot-Installer' }
                $response = Invoke-RestMethod -Uri $apiUrl -Headers $headers
                $releases = if ($Tag) { @($response) } else { @($response) }
                $asset = $null
                $releaseTag = $null
                foreach ($rel in $releases) {
                    $found = $rel.assets | Where-Object { $_.name -eq 'hopscot-windows-x86_64.zip' } | Select-Object -First 1
                    if ($found) {
                        $asset = $found
                        $releaseTag = $rel.tag_name
                        break
                    }
                }
                if (-not $asset) {
                    throw "No hopscot-windows-x86_64.zip release asset found on GitHub Releases. Download it manually or pass -FromSource."
                }
                $archiveFile = Join-Path $tempStage 'hopscot-windows-x86_64.zip'
                Write-Host "Downloading $($asset.name) ($releaseTag)..."
                Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $archiveFile -Headers $headers
            }

            $extractDir = Join-Path $tempStage 'extracted'
            Expand-Archive -Path $archiveFile -DestinationPath $extractDir -Force
            $exeItem = Get-ChildItem -Path $extractDir -Filter 'hopscot.exe' -Recurse | Select-Object -First 1
            if (-not $exeItem) { throw 'hopscot.exe missing inside downloaded archive.' }
            $payloadDir = $exeItem.DirectoryName
        }

        Stop-RunningHopscot
        New-Item -ItemType Directory -Force -Path $destination | Out-Null
        Copy-Item -Path (Join-Path $payloadDir '*') -Destination $destination -Recurse -Force
    } finally {
        if ($tempStage -and (Test-Path $tempStage)) {
            Remove-Item -Path $tempStage -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    return $false
}

function Ensure-FirewallRule([string]$ExePath) {
    $specs = @(
        @{ Name = 'Hopscot UDP 4242'; Proto = 'UDP'; Port = 4242 },
        @{ Name = 'Hopscot TCP 4242'; Proto = 'TCP'; Port = 4242 },
        @{ Name = 'Hopscot UDP 4243'; Proto = 'UDP'; Port = 4243 }
    )
    $cmds = @()
    foreach ($spec in $specs) {
        $existing = Get-NetFirewallRule -DisplayName $spec.Name -ErrorAction SilentlyContinue
        if ($existing) {
            Write-Host "Firewall rule '$($spec.Name)' already exists."
        } else {
            $cmds += "New-NetFirewallRule -DisplayName '$($spec.Name)' -Direction Inbound -Action Allow -Protocol $($spec.Proto) -LocalPort $($spec.Port) -Program '$ExePath' -Profile Private,Domain -RemoteAddress LocalSubnet | Out-Null"
        }
    }
    if ($cmds.Count -eq 0) {
        return
    }
    $combined = $cmds -join '; '
    if (Test-IsAdmin) {
        Invoke-Expression $combined
        Write-Host "Added Windows Firewall rules for Hopscot (UDP 4242/4243, TCP 4242)."
        return
    }
    if (-not [Environment]::UserInteractive) {
        Write-Host "Non-interactive session; run this in Administrator PowerShell to allow Hopscot ports:"
        Write-Host "  $combined"
        return
    }
    $reply = Read-Host 'Allow Hopscot LAN ports (UDP 4242/4243, TCP 4242) through Windows Firewall for Private networks? (Y/n)'
    if ($reply -and $reply.Trim().ToLowerInvariant().StartsWith('n')) {
        Write-Host "Skipped firewall rules. If peers cannot connect, run in Administrator PowerShell:"
        Write-Host "  $combined"
        return
    }
    try {
        $proc = Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -PassThru -ArgumentList @('-NoProfile', '-Command', $combined)
        if ($proc.ExitCode -eq 0) {
            Write-Host "Added Windows Firewall rules for Hopscot (UDP 4242/4243, TCP 4242)."
        } else {
            Write-Warning "Firewall rule command returned exit code $($proc.ExitCode). You can add it manually from Admin PowerShell."
        }
    } catch {
        Write-Warning "Could not elevate to add firewall rules. Run in Administrator PowerShell:"
        Write-Host "  $combined"
    }
}

$isConsoleBuild = $false
if ($FromSource) {
    $isConsoleBuild = Install-FromSourceBuild
} else {
    $isConsoleBuild = Install-FromReleaseBinary
}

$exe = Join-Path $destination 'hopscot.exe'
$uiExe = Join-Path $destination 'hopscot-ui.exe'
$menuTarget = if (Test-Path $uiExe) { $uiExe } else { $exe }
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Hopscot.lnk'
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($menu)
$shortcut.TargetPath = $menuTarget
if ((-not (Test-Path $uiExe)) -and $isConsoleBuild) {
    $shortcut.Arguments = 'daemon'
} else {
    $shortcut.Arguments = ''
}
$shortcut.WorkingDirectory = $destination
$shortcut.Description = 'Hopscot mouse and keyboard sharing'
$shortcut.Save()

if (-not $SkipFirewall) {
    Ensure-FirewallRule -ExePath $exe
}

$publicProfiles = Get-NetConnectionProfile -ErrorAction SilentlyContinue | Where-Object { $_.NetworkCategory -eq 'Public' }
if ($publicProfiles) {
    Write-Warning 'One or more network profiles are set to Public (Windows Firewall blocks Private rules on Public networks):'
    foreach ($p in $publicProfiles) {
        Write-Warning "  - $($p.InterfaceAlias) ($($p.Name)): change to Private in Windows Settings -> Network & internet -> Properties."
    }
}

Write-Host ''
Write-Host "Installed Hopscot to $destination and added Start Menu shortcut 'Hopscot'."
Write-Host 'No autostart enabled; existing pairing/configuration in %LOCALAPPDATA%\hopscot were preserved.'
$ips = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
    Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } |
    Select-Object -ExpandProperty IPAddress
if ($ips) {
    Write-Host ("This PC's LAN IPv4 address(es): " + ($ips -join ', '))
}

if (-not $SkipLaunch -and -not $isConsoleBuild) {
    Start-Process -FilePath $exe -WorkingDirectory $destination
    Write-Host 'Launched Hopscot GUI. Click the fingerprint icon/button or copy it to pair with your other PC.'
}
