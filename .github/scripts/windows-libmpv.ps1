# Downloads libmpv like build.yml does and makes it available to the linker and at runtime.
$ErrorActionPreference = "Stop"
$headers = @{ "User-Agent" = "nostube-ci" }
if ($env:GH_TOKEN) { $headers.Authorization = "Bearer $env:GH_TOKEN" }
$release = Invoke-RestMethod -Uri "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest" -Headers $headers
$asset = $release.assets | Where-Object { $_.name -match '^mpv-dev-x86_64-\d+.*\.7z$' } | Select-Object -First 1
if (-not $asset) { throw "No mpv-dev-x86_64 archive in the latest release" }
Write-Host "Downloading $($asset.name)"
$work = Join-Path $env:RUNNER_TEMP "mpv"
New-Item -ItemType Directory -Force -Path $work | Out-Null
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile "$work\mpv-dev.7z"
7z x "$work\mpv-dev.7z" "-o$work\dev" -y | Out-Null

$lib = Join-Path $work "lib"
New-Item -ItemType Directory -Force -Path $lib | Out-Null
Copy-Item (Get-ChildItem "$work\dev" -Recurse -Filter "libmpv-2.dll" | Select-Object -First 1).FullName $lib
$def = Get-ChildItem "$work\dev" -Recurse -Filter "mpv.def" | Select-Object -First 1
if ($def) {
  $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
  $libExe = & $vswhere -latest -products * -find "VC\Tools\MSVC\**\bin\Hostx64\x64\lib.exe" | Select-Object -First 1
  & $libExe /def:$($def.FullName) /name:libmpv-2.dll /out:"$lib\mpv.lib" /machine:x64
} else {
  Copy-Item (Get-ChildItem "$work\dev" -Recurse -Filter "libmpv.dll.a" | Select-Object -First 1).FullName "$lib\mpv.lib"
}
"MPV_LIB_DIR=$lib" >> $env:GITHUB_ENV
"LIB=$lib;$env:LIB" >> $env:GITHUB_ENV
$lib >> $env:GITHUB_PATH
