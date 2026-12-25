<#
@file check-tools.ps1
@brief 빌드 전에 실행기의 구조와 필요한 도구를 확인하고, 맞지 않으면 바로 멈춘다.
#>
param([Parameter(Mandatory)][ValidateSet('arm64', 'x64')][string]$Arch)

$ErrorActionPreference = 'Stop'
$os = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLower()
"OS: $([Environment]::OSVersion.Version) $os, CPU $env:NUMBER_OF_PROCESSORS"
"PowerShell: $($PSVersionTable.PSVersion) $([Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture)"
if ($os -ne $Arch) { throw "OS architecture is $os, expected $Arch" }

rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --no-self-update
if ($LASTEXITCODE) { throw 'Rust toolchain install failed' }
rustc -vV
if ($LASTEXITCODE) { throw 'rustc does not run' }

$node = node -p 'process.version + " " + process.arch'
"Node: $node"
if ($node -notmatch " $Arch$") { throw "Node is $node, expected $Arch" }

# ring은 ARM64 Windows용 어셈블리를 clang으로 빌드한다.
if ($Arch -eq 'arm64' -and -not (Get-Command clang -ErrorAction SilentlyContinue)) {
    $llvm = "$env:ProgramFiles\LLVM\bin"
    if (-not (Test-Path "$llvm\clang.exe")) { throw 'clang not found' }
    $llvm | Out-File $env:GITHUB_PATH -Append
    "clang: added $llvm to PATH"
}

$winget = Get-Command winget -ErrorAction SilentlyContinue
"winget: $(if ($winget) { winget --version } else { 'not found' })"
$webview = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
"WebView2: $(if (Test-Path $webview) { (Get-ItemProperty $webview).pv } else { 'not found' })"
$volume = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume'
"Recycle bin capacity records: $(@(Get-ChildItem $volume -ErrorAction SilentlyContinue).Count)"
exit 0
