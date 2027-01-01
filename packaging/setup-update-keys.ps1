# Run once. Makes the update keys, adds them to GitHub, puts the public keys in
# the code and makes a backup with your password.
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
Set-Location $repo
$keys = "$HOME\conn-keys"
$backup = "$HOME\conn-keys-backup.7z"
$zip = "$env:ProgramFiles\7-Zip\7z.exe"

function Assert-Ok($what) { if ($LASTEXITCODE -ne 0) { throw "$what failed." } }

if (-not (Test-Path $zip)) {
    winget install --id 7zip.7zip --exact --source winget
    Assert-Ok '7-Zip install'
}

# A second run keeps the keys: new keys would stop updates of installed apps.
if (-not (Test-Path "$keys\mldsa.key")) {
    $public = cargo run -q -p conn-release -- keys $keys
    Assert-Ok 'Key creation'
    $code = 'crates\conn-core\src\update.rs'
    $text = [IO.File]::ReadAllText("$repo\$code")
    foreach ($line in $public) {
        if ($line -match '^(ED25519|MLDSA)_KEY = ([0-9a-f]+)$') {
            $text = $text.Replace("REPLACE_ME_UPDATE_$($Matches[1])_PUBLIC_KEY", $Matches[2])
        }
    }
    [IO.File]::WriteAllText("$repo\$code", $text)
    [IO.File]::WriteAllLines("$keys\public.txt", [string[]]$public)
}

Get-Content "$keys\ed25519.key" -Raw | gh secret set CONN_UPDATE_ED25519_KEY --repo JasonPieterK/conn
Assert-Ok 'GitHub secret ED25519'
Get-Content "$keys\mldsa.key" -Raw | gh secret set CONN_UPDATE_MLDSA_KEY --repo JasonPieterK/conn
Assert-Ok 'GitHub secret MLDSA'

Write-Host "`nPick a password for the backup. Do not lose it."
if (Test-Path $backup) { Remove-Item $backup }
& $zip a -p -mhe=on $backup "$keys\*"
Assert-Ok 'Backup'

Write-Host "`nDone. Copy $backup to a USB drive or cloud storage."
Write-Host 'Then tell Claude: keys done.'
