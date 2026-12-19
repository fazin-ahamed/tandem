# SPDX-License-Identifier: AGPL-3.0-only
#
# Installs the Tandem recorder, tandem.exe, for the current user on Windows (x86_64).
#
#   powershell -ExecutionPolicy Bypass -File install.ps1
#   $env:TANDEM_VERSION = 'v3.1.0'            # pin a release (default: the latest release)
#   $env:TANDEM_RELEASE_BASE = 'http://127.0.0.1:8000'   # read from here instead (https, or http on
#                                                        # localhost or 127.0.0.1 only; for tests)
#
# GitHub's latest skips a pre-release, so a tag with -beta in it must be named with
# TANDEM_VERSION. The installer says so when latest has nothing to offer.
#
# It downloads the zip for this system and SHA256SUMS, checks the zip's SHA-256 against
# SHA256SUMS, and only then unpacks it and installs tandem.exe to
# %LOCALAPPDATA%\Programs\Tandem\bin. It needs no administrator rights, does not change PATH
# and does not run `tandem setup`. The binary is not code-signed, so Windows may warn.
#
# Everything is inside Install-Tandem, which is called on the last line. A download cut short
# before that line runs nothing.

function Get-TandemFile([string]$Url, [string]$Path) {
  try {
    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Path
  } catch {
    if ($script:fromLatest) {
      throw "could not download $Url. GitHub's latest skips a pre-release, so the newest release may be one. Name it: `$env:TANDEM_VERSION = 'v3.0.0-beta.2', then run this file again. If no release is published yet, see packaging/README.md."
    }
    throw "could not download $Url. If this release is not published yet, see packaging/README.md."
  }
}

function Install-Tandem {
  $ErrorActionPreference = 'Stop'
  $repo = 'fazin-ahamed/tandem'

  if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'This installer is for Windows. On Linux and macOS use install.sh.'
  }
  $cpu = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
  if ($cpu -ne 'AMD64') {
    throw "Unsupported CPU: $cpu. Only x86_64 (AMD64) Windows is published."
  }
  if (-not $env:LOCALAPPDATA) { throw 'LOCALAPPDATA is not set, so there is no per-user folder to install into.' }

  $asset = 'tandem-recorder-x86_64-pc-windows-msvc.zip'
  $version = if ($env:TANDEM_VERSION) { $env:TANDEM_VERSION } else { 'latest' }
  if ($version -ne 'latest' -and $version -notmatch '^v3\.[0-9A-Za-z][0-9A-Za-z.-]*$') {
    throw "TANDEM_VERSION must look like v3.1.0, or be left unset (got: $version)"
  }

  if ($env:TANDEM_RELEASE_BASE) {
    $base = $env:TANDEM_RELEASE_BASE.TrimEnd('/')
    if ($base -match '[\s@"''`]') { throw 'TANDEM_RELEASE_BASE contains characters that are not allowed' }
    $allowed = ($base -match '^https://[^/]+') -or ($base -match '^http://(localhost|127\.0\.0\.1)(:\d+)?(/|$)')
    if (-not $allowed) {
      throw 'TANDEM_RELEASE_BASE must be https://, or http:// on localhost or 127.0.0.1'
    }
  } elseif ($version -eq 'latest') {
    $base = "https://github.com/$repo/releases/latest/download"
  } else {
    $base = "https://github.com/$repo/releases/download/$version"
  }
  # Tells Get-TandemFile to name TANDEM_VERSION when "latest" has nothing to offer.
  $script:fromLatest = (-not $env:TANDEM_RELEASE_BASE) -and ($version -eq 'latest')

  $binDir = Join-Path $env:LOCALAPPDATA 'Programs\Tandem\bin'
  $docDir = Join-Path $env:LOCALAPPDATA 'Programs\Tandem\doc'
  $target = Join-Path $binDir 'tandem.exe'
  $staging = Join-Path $binDir 'tandem.exe.new'
  $work = Join-Path ([IO.Path]::GetTempPath()) ('tandem-install-' + [guid]::NewGuid().ToString('N'))

  try {
    New-Item -ItemType Directory -Path $work | Out-Null
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    Write-Host "Downloading Tandem recorder ($version) for Windows x86_64"
    $sums = Join-Path $work 'SHA256SUMS'
    Get-TandemFile "$base/SHA256SUMS" $sums
    $expected = @()
    foreach ($line in Get-Content -LiteralPath $sums) {
      if ($line -match '^([0-9a-fA-F]{64}) [ *](.+)$' -and $Matches[2] -eq $asset) {
        $expected += $Matches[1].ToLowerInvariant()
      }
    }
    if ($expected.Count -ne 1) { throw "SHA256SUMS has no single entry for $asset. Nothing was installed." }

    $zip = Join-Path $work $asset
    Get-TandemFile "$base/$asset" $zip
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    if ($actual -ne $expected[0]) {
      throw "Checksum mismatch for $asset: expected $($expected[0]), got $actual. Nothing was installed."
    }
    Write-Host 'Checksum OK'

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
      $names = @($archive.Entries | ForEach-Object { $_.FullName })
    } finally {
      $archive.Dispose()
    }
    $known = @('tandem.exe', 'tandem-tray.exe', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'README.md')
    foreach ($name in $names) {
      if ($known -notcontains $name) { throw "The archive has an unexpected entry, $name. Nothing was installed." }
    }
    if ($names -notcontains 'tandem.exe') { throw 'The archive has no tandem.exe. Nothing was installed.' }

    $unpack = Join-Path $work 'unpack'
    Expand-Archive -LiteralPath $zip -DestinationPath $unpack
    $versionLine = & (Join-Path $unpack 'tandem.exe') --version
    if ($LASTEXITCODE -ne 0) { throw 'The downloaded tandem.exe does not run on this system. Nothing was installed.' }

    New-Item -ItemType Directory -Force -Path $binDir, $docDir | Out-Null
    if (Test-Path -LiteralPath $target) { Write-Host "Replacing the existing $target" }
    Copy-Item -LiteralPath (Join-Path $unpack 'tandem.exe') -Destination $staging -Force
    Move-Item -LiteralPath $staging -Destination $target -Force
    # The tray widget, which `tandem setup` starts at sign-in.
    if ($names -contains 'tandem-tray.exe') {
      $tray = Join-Path $binDir 'tandem-tray.exe'
      Copy-Item -LiteralPath (Join-Path $unpack 'tandem-tray.exe') -Destination "$tray.new" -Force
      Move-Item -LiteralPath "$tray.new" -Destination $tray -Force
    }
    foreach ($file in 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'README.md') {
      Copy-Item -LiteralPath (Join-Path $unpack $file) -Destination (Join-Path $docDir $file) -Force
    }

    Write-Host ''
    Write-Host "Installed $versionLine to $target"
    Write-Host "Documents: $docDir"
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not (($userPath -split ';') -contains $binDir)) {
      Write-Host ''
      Write-Host "$binDir is not on your PATH. The installer does not change PATH. Add that folder under"
      Write-Host 'Settings, System, About, Advanced system settings, Environment Variables, then open a new terminal.'
    }
    Write-Host ''
    Write-Host 'Next, see what setup would change, then run it:'
    Write-Host '  tandem setup --dry-run'
    Write-Host '  tandem setup'
    Write-Host 'Plain setup connects your tools, starts the recorder and pairs this computer with the hosted'
    Write-Host 'Tandem service in your browser. Two ways to change that:'
    Write-Host '  tandem setup --offline      no pairing, so nothing leaves this computer until you run tandem login'
    Write-Host '  tandem setup --server URL   pair with another Tandem server instead'
    Write-Host 'Starting tandem.exe with no arguments does the same thing, which is what a double click does.'
    Write-Host 'The installer did not run setup. The binary is not code-signed, so Windows may show a warning.'
  } finally {
    if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Force }
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force }
  }
}

Install-Tandem
