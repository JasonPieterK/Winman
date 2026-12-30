# Fill in the winget manifests for an installer that was just built. This only
# writes files; submitting them to winget is a separate step that you do
# yourself, once the installer is published.
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Installer,
    [Parameter(Mandatory)] [string] $Out,
    # Where the installer will be published.
    [string] $Url = "REPLACE_ME_RELEASE_URL/conn-setup.exe"
)
$hash = (Get-FileHash $Installer -Algorithm SHA256).Hash
New-Item -ItemType Directory $Out -Force | Out-Null
foreach ($file in Get-ChildItem "$PSScriptRoot\winget\*.yaml") {
    (Get-Content $file -Raw).
        Replace('REPLACE_ME_RELEASE_URL/conn-setup.exe', $Url).
        Replace('REPLACE_ME_SHA256', $hash) -replace 'PackageVersion: .*', "PackageVersion: $Version" |
        Set-Content "$Out\$($file.Name)" -NoNewline
}
