<#
@file verify-windows.ps1
@brief 빌드한 CLI와 데스크톱 앱을 실제로 실행해 구조, 종료 코드, 세 언어, 배포 파일 선택, 창 표시를 확인한다.

자료는 임시 폴더(PATCHCRAB_DATA_DIR)에만 저장한다. 결과와 화면 캡처는 OutDir에 남긴다.
창을 띄우지 않으려면 -SkipDesktop을 쓴다.
#>
param(
    [Parameter(Mandatory)][ValidateSet('arm64', 'x64')][string]$Arch,
    [Parameter(Mandatory)][string]$BinDir,
    [Parameter(Mandatory)][string]$OutDir,
    [switch]$SkipDesktop
)

$ErrorActionPreference = 'Stop'
$cli = (Resolve-Path "$BinDir/pcrab.exe").Path
$desktop = (Resolve-Path "$BinDir/patchcrab-desktop.exe").Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$work = Join-Path ([IO.Path]::GetTempPath()) "patchcrab-verify-$PID"
New-Item -ItemType Directory -Force $work | Out-Null
$failures = [Collections.Generic.List[string]]::new()
$log = [Collections.Generic.List[string]]::new()

function Write-Result([string]$text) {
    $log.Add($text)
    Write-Host $text
}

function Assert-That([bool]$ok, [string]$name, [string]$detail) {
    Write-Result "$(if ($ok) { 'PASS' } else { 'FAIL' }) $name | $detail"
    if (-not $ok) { $failures.Add($name) }
}

# 콘솔 인코딩에 따라 한글과 일본어가 깨지지 않도록 출력을 UTF-8로 직접 읽는다.
function Invoke-PatchCrab([string]$dataDir, [string[]]$arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($cli)
    $arguments | ForEach-Object { $info.ArgumentList.Add($_) }
    $info.Environment['PATCHCRAB_DATA_DIR'] = $dataDir
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = [Diagnostics.Process]::Start($info)
    $stderr = $process.StandardError.ReadToEndAsync()
    $stdout = $process.StandardOutput.ReadToEnd()
    $process.WaitForExit()
    [pscustomobject]@{ Code = $process.ExitCode; Out = $stdout; Err = $stderr.Result }
}

function Get-PeMachine([string]$path) {
    $bytes = [IO.File]::ReadAllBytes($path)
    [BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3C) + 4)
}

function Get-UserDataState {
    "$env:APPDATA\PatchCrab", "$env:LOCALAPPDATA\PatchCrab" | ForEach-Object {
        if (Test-Path $_) {
            Get-ChildItem $_ -Recurse -File | ForEach-Object { "$($_.FullName) $($_.Length) $($_.LastWriteTimeUtc.Ticks)" }
        } else {
            "$_ missing"
        }
    } | Out-String
}

$userDataBefore = Get-UserDataState

# 1. 실행 파일 구조
$expectedMachine = if ($Arch -eq 'arm64') { 0xAA64 } else { 0x8664 }
foreach ($file in $cli, $desktop) {
    $machine = Get-PeMachine $file
    Assert-That ($machine -eq $expectedMachine) "pe-machine $(Split-Path $file -Leaf)" ('0x{0:X4}, {1:N0} bytes' -f $machine, (Get-Item $file).Length)
}

# 2. 이 PC의 설치 목록 검색과 확인. winget이나 GitHub 요청 한도에 따라 20이 나올 수 있어 값을 기록한다.
$data = "$work/data"
$scan = Invoke-PatchCrab $data 'scan', '--json'
$scan.Out | Set-Content "$OutDir/scan.json"
$scan.Err | Set-Content "$OutDir/scan.stderr.txt"
$scanJson = $scan.Out | ConvertFrom-Json
Assert-That ($scan.Code -in 0, 20 -and $scanJson.schema_version -eq '2.0') 'scan' "exit $($scan.Code)"

$check = Invoke-PatchCrab $data 'check', '--no-rescan', '--json'
$check.Out | Set-Content "$OutDir/check.json"
$check.Err | Set-Content "$OutDir/check.stderr.txt"
$checkJson = $check.Out | ConvertFrom-Json
Assert-That ($check.Code -in 0, 10, 20 -and $checkJson.schema_version -eq '2.0') 'check' "exit $($check.Code)"

$list = Invoke-PatchCrab $data 'list', '--json'
$list.Out | Set-Content "$OutDir/list.json"
$listJson = $list.Out | ConvertFrom-Json
Assert-That ($list.Code -eq 0 -and $listJson.summary.total -gt 0) 'list' "exit $($list.Code), total $($listJson.summary.total), outdated $($listJson.summary.outdated), github $($listJson.summary.github_linked)"

$missing = Invoke-PatchCrab $data 'show', 'no-such-app-00000000', '--json'
Assert-That ($missing.Code -eq 3) 'exit-code unknown id' "exit $($missing.Code), expected 3"
$usage = Invoke-PatchCrab $data 'list', '--no-such-option'
Assert-That ($usage.Code -eq 2) 'exit-code bad option' "exit $($usage.Code), expected 2"

# 3. 설치 파일을 받지 않고 실제 릴리스의 파일 이름으로 선택 규칙을 확인한다.
$samples = @(
    @{ Name = 'ripgrep'; Exe = 'rg'; Version = '13.0.0'; Repo = 'BurntSushi/ripgrep'; Arm64 = 'aarch64-pc-windows'; X64 = 'x86_64-pc-windows' }
    @{ Name = 'delta'; Exe = 'delta'; Version = '0.15.0'; Repo = 'dandavison/delta'; Arm64 = 'x86_64-pc-windows'; X64 = 'x86_64-pc-windows' }
)
$assetData = "$work/asset-data"
foreach ($sample in $samples) {
    $dir = "$work/apps/$($sample.Name)-$($sample.Version)"
    New-Item -ItemType Directory -Force $dir | Out-Null
    Set-Content "$dir/$($sample.Exe).exe" 'MZ sample'
    $registered = Invoke-PatchCrab $assetData 'register', $dir, '--name', $sample.Name, '--repo', $sample.Repo, '--json'
    $id = ($registered.Out | ConvertFrom-Json).app.id
    $checked = Invoke-PatchCrab $assetData 'check', '--id', $id, '--no-rescan', '--json'
    $plan = Invoke-PatchCrab $assetData 'update', $id, '--json'
    $plan.Out | Set-Content "$OutDir/plan-$($sample.Name).json"
    if ($checked.Code -ne 10) {
        # 요청 한도처럼 규칙과 관계없는 이유로 릴리스를 읽지 못한 경우이다.
        Write-Result "SKIP asset $($sample.Name) | check exit $($checked.Code): $($checked.Err.Trim())"
        continue
    }
    $item = ($plan.Out | ConvertFrom-Json).items[0]
    $expected = if ($Arch -eq 'arm64') { $sample.Arm64 } else { $sample.X64 }
    Assert-That ("$($item.selected_asset.name)" -match $expected) "asset $($sample.Name)" "selected '$($item.selected_asset.name)' ($($item.selected_asset.reason)), block '$($item.block_code)', candidates: $($item.asset_candidates.name -join ', ')"
}
$outdated = Invoke-PatchCrab $assetData 'list', '--outdated', '--json'
$expectedCode = if (($outdated.Out | ConvertFrom-Json).summary.outdated -gt 0) { 10 } else { 0 }
Assert-That ($outdated.Code -eq $expectedCode) 'exit-code list --outdated' "exit $($outdated.Code), expected $expectedCode"

# 4. 세 언어. 프로그램 이름에 섞인 글자에 영향을 받지 않도록 견본 두 개만 있는 목록과 도움말로 확인한다.
$hangul = '[\uAC00-\uD7A3]'
$kana = '[\u3040-\u30FF]'
foreach ($lang in 'ko', 'en', 'ja') {
    $texts = Invoke-PatchCrab $assetData '--lang', $lang, 'list'
    $help = Invoke-PatchCrab $assetData '--lang', $lang, '--help'
    $text = $texts.Out + $help.Out
    $text | Set-Content "$OutDir/text-$lang.txt"
    $ok = switch ($lang) {
        'ko' { $text -match $hangul -and $text -notmatch $kana }
        'en' { $text -notmatch $hangul -and $text -notmatch $kana }
        'ja' { $text -match $kana -and $text -notmatch $hangul }
    }
    Assert-That ($ok -and $texts.Code -eq 0 -and $help.Code -eq 0) "language $lang" ($texts.Out -split "`r?`n")[0]
}

# 5. winget이 이 구조에서 내는 설치 항목 ID를 남긴다.
if (Get-Command winget -ErrorAction SilentlyContinue) {
    $output = winget list --details --output-locale en-US --disable-interactivity --accept-source-agreements
    $wingetCode = $LASTEXITCODE
    $ids = $output | Select-String 'Local Identifier: (ARP\\\w+\\\w+)' |
        ForEach-Object { $_.Matches[0].Groups[1].Value } | Group-Object
    if ($ids) {
        Write-Result "INFO winget identifiers | $(($ids | ForEach-Object { "$($_.Name) x$($_.Count)" }) -join ', ')"
    } else {
        # 오래된 winget은 --details를 모른다. 이유를 알 수 있게 첫 줄들을 남긴다.
        $head = $output | Where-Object { $_ -match '\w' } | Select-Object -First 4
        Write-Result "INFO winget identifiers | none, winget $(winget --version) exit ${wingetCode}: $($head -join ' / ')"
    }
} else {
    Write-Result 'INFO winget identifiers | winget not found'
}

# 6. 데스크톱 창
if ($SkipDesktop) {
    Write-Result 'SKIP desktop | -SkipDesktop'
} else {
    Add-Type -AssemblyName System.Drawing, System.Windows.Forms
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NativeWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("kernel32.dll")] public static extern bool IsWow64Process2(IntPtr process, out ushort processMachine, out ushort nativeMachine);
}
'@
    $info = [Diagnostics.ProcessStartInfo]::new($desktop)
    $info.Environment['PATCHCRAB_DATA_DIR'] = $data
    $info.UseShellExecute = $false
    $app = [Diagnostics.Process]::Start($info)
    try {
        $deadline = (Get-Date).AddSeconds(60)
        while (-not $app.HasExited -and $app.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 500
            $app.Refresh()
        }
        if ($app.HasExited) { throw "process exited with code $($app.ExitCode)" }
        $window = $app.MainWindowHandle
        if ($window -eq 0) { throw 'no window within 60 seconds' }
        # WebView2가 첫 화면을 그릴 때까지 기다린다.
        Start-Sleep -Seconds 15
        $app.Refresh()
        [uint16]$processMachine = 0
        [uint16]$nativeMachine = 0
        [void][NativeWindow]::IsWow64Process2($app.Handle, [ref]$processMachine, [ref]$nativeMachine)
        Assert-That ($app.Responding -and [NativeWindow]::IsWindowVisible($window)) 'desktop window' ("title '{0}', native machine 0x{1:X4}, emulated machine 0x{2:X4} (0 = native)" -f $app.MainWindowTitle, $nativeMachine, $processMachine)

        $rect = [NativeWindow+Rect]::new()
        [void][NativeWindow]::GetWindowRect($window, [ref]$rect)
        $bitmap = [Drawing.Bitmap]::new($rect.Right - $rect.Left, $rect.Bottom - $rect.Top)
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $dc = $graphics.GetHdc()
        # 2 = PW_RENDERFULLCONTENT. 다른 창에 가려지거나 화면보다 커도 WebView2 내용까지 그린다.
        $printed = [NativeWindow]::PrintWindow($window, $dc, 2)
        $graphics.ReleaseHdc($dc)
        $bitmap.Save("$OutDir/desktop.png")
        $colors = [Collections.Generic.HashSet[int]]::new()
        for ($x = 0; $x -lt $bitmap.Width; $x += 4) {
            for ($y = 0; $y -lt $bitmap.Height; $y += 4) { [void]$colors.Add($bitmap.GetPixel($x, $y).ToArgb()) }
        }
        # 빈 화면이나 오류 화면은 색이 몇 개뿐이다.
        Assert-That ($printed -and $colors.Count -gt 50) 'desktop capture' "$($bitmap.Width)x$($bitmap.Height), $($colors.Count) colors sampled"
    } catch {
        Assert-That $false 'desktop' "$_"
    } finally {
        if (-not $app.HasExited) { $app.Kill($true) }
        $screen = [Windows.Forms.SystemInformation]::VirtualScreen
        Write-Result "INFO screen | $($screen.Width)x$($screen.Height)"
    }
}

Assert-That ((Get-UserDataState) -eq $userDataBefore) 'user data untouched' 'APPDATA and LOCALAPPDATA PatchCrab folders'
$log | Set-Content "$OutDir/result.txt"
if ($env:GITHUB_STEP_SUMMARY) {
    '```', $log, '```' | Out-File $env:GITHUB_STEP_SUMMARY -Append
}
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
if ($failures.Count) {
    Write-Host "Failed: $($failures -join ', ')"
    exit 1
}
# 적지 않으면 마지막으로 실행한 winget의 종료 코드가 이 스크립트의 결과가 된다.
exit 0
