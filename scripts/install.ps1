[CmdletBinding()]
param(
  [string]$Version = "latest",
  [string]$InstallDir = "$env:LOCALAPPDATA\Programs\wol-popup-secrets-to-ai\bin"
)
$ErrorActionPreference = "Stop"
$Repo = "WolCarlos/wol-popup-secrets-to-ai"
$Target = "x86_64-pc-windows-msvc"
$Archive = "wol-popup-secrets-to-ai-$Target.zip"
$Base = if ($Version -eq "latest") { "https://github.com/$Repo/releases/latest/download" } else { "https://github.com/$Repo/releases/download/$Version" }
$Temp = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $Temp | Out-Null
try {
  $ArchivePath = Join-Path $Temp $Archive
  $ChecksumPath = Join-Path $Temp "SHA256SUMS"
  Invoke-WebRequest -Uri "$Base/$Archive" -OutFile $ArchivePath
  Invoke-WebRequest -Uri "$Base/SHA256SUMS" -OutFile $ChecksumPath
  $Expected = (Get-Content $ChecksumPath | Where-Object { $_ -match " $([regex]::Escape($Archive))$" } | ForEach-Object { $_.Split()[0] })
  if (-not $Expected) { throw "Checksum entry not found" }
  $Actual = (Get-FileHash -Algorithm SHA256 $ArchivePath).Hash.ToLowerInvariant()
  if ($Expected.ToLowerInvariant() -ne $Actual) { throw "Checksum mismatch" }

  if (Get-Command cosign -ErrorAction SilentlyContinue) {
    Invoke-WebRequest -Uri "$Base/$Archive.sig" -OutFile "$ArchivePath.sig"
    Invoke-WebRequest -Uri "$Base/$Archive.pem" -OutFile "$ArchivePath.pem"
    cosign verify-blob --signature "$ArchivePath.sig" --certificate "$ArchivePath.pem" --certificate-identity-regexp "https://github.com/$Repo/" --certificate-oidc-issuer "https://token.actions.githubusercontent.com" $ArchivePath
  } else {
    Write-Warning "cosign not found: SHA-256 verified; signature verification skipped"
  }

  Expand-Archive -Path $ArchivePath -DestinationPath $Temp -Force
  New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
  Copy-Item (Join-Path $Temp "wol-popup-secrets-to-ai.exe") $InstallDir -Force
  $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
  if (($UserPath -split ";") -notcontains $InstallDir) {
    [Environment]::SetEnvironmentVariable("Path", "$UserPath;$InstallDir", "User")
  }
  Write-Host "Installed $InstallDir\wol-popup-secrets-to-ai.exe"
  Write-Host "Restart the terminal, then run: wol-popup-secrets-to-ai setup --help"
} finally {
  Remove-Item -Recurse -Force $Temp -ErrorAction SilentlyContinue
}
