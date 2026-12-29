# Sign the files given as arguments. Without a certificate nothing is signed,
# and the build says so.
if (-not $env:CODESIGN_PFX) {
    Write-Output "::notice::REPLACE_ME_CODESIGN_CERT: no signing certificate, so the files are not signed"
    exit 0
}
$pfx = Join-Path $env:RUNNER_TEMP "conn-sign.pfx"
[IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:CODESIGN_PFX))
try {
    $tool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
        Sort-Object FullName | Select-Object -Last 1
    & $tool.FullName sign /f $pfx /p $env:CODESIGN_PASSWORD /fd sha256 /tr http://timestamp.digicert.com /td sha256 @args
    if ($LASTEXITCODE -ne 0) { exit 1 }
} finally {
    Remove-Item $pfx -Force
}
