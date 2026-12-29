<#
@file test-installer.ps1
@brief 만든 설치 파일을 실제로 설치하고 제거해 PATH, 설정과 백업, 실행 중인 작업이 지켜지는지 확인한다.

이 계정에 실제로 설치하고 사용자 PATH를 바꾸며 창과 소리가 나므로, 쓰고 버리는 GitHub의 PC에서만 실행한다.
그 밖의 PC에서는 아무것도 하지 않고 끝낸다. 이미 설치했거나 자료가 있는 계정이면 바꾸지 않고 실패한다.
#>
param(
    [Parameter(Mandatory)][ValidateSet('arm64', 'x64')][string]$Arch,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$ReleaseDir,
    [Parameter(Mandatory)][string]$OutDir
)

if (-not $env:CI -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    Write-Host 'GitHub가 제공하는 PC가 아니어서 아무것도 하지 않음. 이 스크립트는 실제로 설치하고 사용자 PATH를 바꿈'
    exit 0
}

$ErrorActionPreference = 'Stop'
$setup = (Resolve-Path "$ReleaseDir/PatchCrab_${Version}_windows_$Arch-setup.exe").Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$home1 = "$env:LOCALAPPDATA\Programs\PatchCrab"
$home2 = "$env:LOCALAPPDATA\Programs\PatchCrab 2"
$config = "$env:APPDATA\PatchCrab"
$data = "$env:LOCALAPPDATA\PatchCrab"
$uninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall'
$environmentKey = 'Environment'
$failures = [Collections.Generic.List[string]]::new()
$log = [Collections.Generic.List[string]]::new()

function Assert-That([bool]$ok, [string]$name, [string]$detail) {
    $line = "$(if ($ok) { 'PASS' } else { 'FAIL' }) $name | $detail"
    $log.Add($line)
    Write-Host $line
    if (-not $ok) { $failures.Add($name) }
}

# 1. 읽는 함수
function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($environmentKey)
    $value = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')
    if ($null -eq $value) { return $null }
    "$($key.GetValueKind('Path')) $value"
}

function Set-UserPath($text) {
    $kind, $value = $text -split ' ', 2
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($environmentKey, $true)
    if ($null -eq $text) { $key.DeleteValue('Path', $false) } else { $key.SetValue('Path', $value, $kind) }
}

function Get-Registrations {
    [Microsoft.Win32.Registry]::CurrentUser, [Microsoft.Win32.Registry]::LocalMachine | ForEach-Object {
        $root = $_.OpenSubKey($uninstallKey)
        if ($root) {
            $root.GetSubKeyNames() | ForEach-Object { $root.OpenSubKey($_) } |
                Where-Object { $_.GetValue('DisplayName') -eq 'PatchCrab' } |
                ForEach-Object { "$($_.GetValue('DisplayVersion')) $($_.GetValue('InstallLocation'))" }
        }
    }
}

# 파일의 이름, 내용, 쓴 시각
function Get-Files([string[]]$folders) {
    $folders | Where-Object { Test-Path $_ } | ForEach-Object { Get-ChildItem $_ -Recurse -File } |
        Sort-Object FullName | ForEach-Object { "$($_.FullName) $((Get-FileHash $_.FullName).Hash) $($_.LastWriteTimeUtc.Ticks)" } | Out-String
}

# `_?=`를 붙이면 제거 프로그램이 임시 폴더로 옮겨 가지 않아 종료 코드를 읽을 수 있다. 대신 자신과 폴더는 지우지 못한다.
function Invoke-Program([string]$file, [string]$arguments) {
    $process = Start-Process $file $arguments -PassThru
    [void]$process.Handle
    if (-not $process.WaitForExit(60000)) {
        Save-Screen 'timeout'
        $process.Kill($true)
        throw "$file $arguments did not finish"
    }
    $process.ExitCode
}

function Invoke-Path([string]$action) {
    $process = Start-Process "$home1\bin\pcrab.exe" "installer-path $action" -PassThru -WindowStyle Hidden
    [void]$process.Handle
    $process.WaitForExit()
    $process.ExitCode
}

# 2. 화면을 다루는 함수. 언어나 배치에 따라 달라지는 글과 좌표를 쓰지 않고 단추의 번호와 종류로 찾는다.
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Ui {
    public delegate bool Callback(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback callback, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, Callback callback, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr window, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr dialog, int id);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    public static string Class(IntPtr window) { var text = new StringBuilder(99); GetClassNameW(window, text, 99); return text.ToString(); }
    public static string Text(IntPtr window) { var text = new StringBuilder(999); GetWindowTextW(window, text, 999); return text.ToString(); }
    // 3은 확인란, 9는 하나만 고르는 단추이다.
    public static int ButtonKind(IntPtr window) { return Class(window) == "Button" ? GetWindowLongW(window, -16) & 15 : -1; }
    public static List<IntPtr> Children(IntPtr parent) {
        var found = new List<IntPtr>();
        EnumChildWindows(parent, (window, _) => { if (IsWindowVisible(window)) found.Add(window); return true; }, IntPtr.Zero);
        return found;
    }
    public static List<IntPtr> Dialogs(int process) {
        var found = new List<IntPtr>();
        EnumWindows((window, _) => {
            uint owner; GetWindowThreadProcessId(window, out owner);
            if (owner == process && IsWindowVisible(window) && Class(window) == "#32770") found.Add(window);
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@

# 창을 주면 다른 창에 가려져 있어도 그 창만 그린다. GitHub의 ARM64 PC는 Windows의 첫 설정 화면이 화면을 모두 가린다.
function Save-Screen([string]$name, $window) {
    $area = [Windows.Forms.SystemInformation]::VirtualScreen
    $bitmap = [Drawing.Bitmap]::new($area.Width, $area.Height)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        if ($window) {
            $dc = $graphics.GetHdc()
            [void][Ui]::PrintWindow($window, $dc, 2)
            $graphics.ReleaseHdc($dc)
        } else {
            $graphics.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
        }
        $bitmap.Save("$OutDir/installer-$name.png")
    } catch {
        Write-Host "INFO screen | $_"
    }
}

# 지금 화면의 종류. 메시지 창이 떠 있으면 그것이 먼저이다. `option`은 폴더와 확인란이 있는 PATH 화면과 제거 확인 화면이다.
function Get-Page($process) {
    $dialogs = [Ui]::Dialogs($process.Id)
    foreach ($dialog in $dialogs) {
        # 설치 창에는 뒤로 단추(3)가 있다.
        if ([Ui]::GetDlgItem($dialog, 3) -eq 0) {
            return [pscustomobject]@{ Kind = 'message'; Window = $dialog; Checks = @(); Text = ([Ui]::Children($dialog) | ForEach-Object { [Ui]::Text($_) }) -join ' / ' }
        }
    }
    if (-not $dialogs.Count) { return [pscustomobject]@{ Kind = 'none' } }
    $window = $dialogs[0]
    $children = [Ui]::Children($window)
    if (-not ($children | Where-Object { [Ui]::Class($_) -eq '#32770' })) { return [pscustomobject]@{ Kind = 'changing' } }
    $checks = @($children | Where-Object { [Ui]::ButtonKind($_) -eq 3 })
    $radios = @($children | Where-Object { [Ui]::ButtonKind($_) -eq 9 })
    $edits = @($children | Where-Object { [Ui]::Class($_) -eq 'Edit' })
    $progress = @($children | Where-Object { [Ui]::Class($_) -eq 'msctls_progress32' })
    $kind = if ($progress) { 'progress' } elseif ($radios) { 'reinstall' } elseif ($edits -and $checks) { 'option' }
        elseif ($checks.Count -ge 2) { 'finish' } elseif ($edits) { 'folder' } else { 'welcome' }
    [pscustomobject]@{ Kind = $kind; Window = $window; Checks = $checks; Text = '' }
}

function Wait-Page($process, [string]$kind) {
    $deadline = (Get-Date).AddSeconds(90)
    while ((Get-Date) -lt $deadline) {
        $process.Refresh()
        if ($process.HasExited) {
            if ($kind -eq 'exit') { return }
            throw "exited with $($process.ExitCode) while waiting for '$kind'"
        }
        $page = Get-Page $process
        if ($page.Kind -eq $kind) {
            $next = [Ui]::GetDlgItem($page.Window, 1)
            if ($kind -eq 'message' -or [Ui]::IsWindowEnabled($next)) { return $page }
        } elseif ($page.Kind -eq 'message') {
            Save-Screen 'message' $page.Window
            throw "unexpected message while waiting for '$kind': $($page.Text)"
        }
        Start-Sleep -Milliseconds 100
    }
    throw "'$kind' did not appear, last page '$($page.Kind)'"
}

# 단추 번호: 1 다음 · 설치 · 마침 · 확인, 2 취소, 6 예, 7 아니요
function Send-Button($process, $page, [int]$id = 1) {
    # 화면을 다 만들기 전에 누르면 무시된다. 다시 누르면 다음 화면이 눌릴 수 있어 한 번만 누른다.
    Start-Sleep -Milliseconds 500
    # WM_COMMAND. 단추를 누르는 메시지(BM_CLICK)는 창이 활성 상태가 아니면 무시된다.
    [void][Ui]::PostMessageW($page.Window, 0x111, $id, [Ui]::GetDlgItem($page.Window, $id))
    $deadline = (Get-Date).AddSeconds(60)
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
        $process.Refresh()
        if ($process.HasExited -or (Get-Page $process).Kind -notin $page.Kind, 'changing') { return }
    }
    throw "button $id did nothing on '$($page.Kind)'"
}

function Test-Checked($check) { [Ui]::SendMessageW($check, 0xF0, 0, 0) -eq 1 }

function Set-Checked($check, [bool]$on) {
    [void][Ui]::SendMessageW($check, 0xF1, [int]$on, 0)
}

function Start-Screens([string]$file, [string]$arguments = '') {
    $process = if ($arguments) { Start-Process $file $arguments -PassThru } else { Start-Process $file -PassThru }
    [void]$process.Handle
    $process
}

# 끝까지 설치하고, PATH 화면에서 처음에 선택되어 있었는지 돌려준다.
function Install-WithScreens([bool]$addPath) {
    $process = Start-Screens $setup
    Send-Button $process (Wait-Page $process 'welcome')
    if (Get-Registrations) { Send-Button $process (Wait-Page $process 'reinstall') }
    Send-Button $process (Wait-Page $process 'folder')
    # 설치를 마친 뒤에도 진행 화면에 머무르며, 끝나야 다음 단추를 누를 수 있다.
    Send-Button $process (Wait-Page $process 'progress')
    $page = Wait-Page $process 'option'
    Save-Screen "path-$addPath" $page.Window
    $before = Test-Checked $page.Checks[0]
    Set-Checked $page.Checks[0] $addPath
    Send-Button $process $page
    $page = Wait-Page $process 'finish'
    $page.Checks | ForEach-Object { Set-Checked $_ $false }
    Send-Button $process $page
    Wait-Page $process 'exit'
    $before
}

function Remove-Leftovers([string]$folder) {
    # `_?=`로 제거하면 제거 프로그램과 빈 폴더가 남는다.
    Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
}

# 3. 시험
if ((Get-Registrations) -or (Test-Path $home1) -or (Test-Path $config) -or (Test-Path $data)) {
    Write-Host '이미 설치했거나 자료가 있는 계정이라 시험하지 않음'
    exit 1
}

$originalPath = Get-UserPath
# 다른 환경 변수를 쓰는 항목과 빈 항목, 공백이 있는 항목
$seed = 'ExpandString %USERPROFILE%\patchcrab-test\bin;;C:\Tools With Space\;"C:\Quoted"'
$added = "$seed;$home1\bin"
$app = $null
$lock = $null
try {
    Set-UserPath $seed

    # 창 없이 설치
    $code = Invoke-Program $setup '/S'
    $files = 'patchcrab-desktop.exe', 'uninstall.exe', 'bin\pcrab.exe', 'licenses\LICENSE.txt', 'licenses\THIRD-PARTY.txt', 'licenses\Pretendard-OFL.txt'
    $missing = @($files | Where-Object { -not (Test-Path "$home1\$_") })
    Assert-That ($code -eq 0 -and -not $missing) 'silent install' "exit $code, missing: $($missing -join ', ')"
    $registrations = @(Get-Registrations)
    Assert-That ($registrations.Count -eq 1 -and $registrations[0] -eq "$Version `"$home1`"") 'registered once' "$registrations"
    Assert-That ((Get-UserPath) -ceq $seed) 'silent install keeps PATH' (Get-UserPath)
    Assert-That (-not (Test-Path $data)) 'install writes no data' $data
    $shown = & "$home1\bin\pcrab.exe" --version
    # 공식 릴리스가 아닌 빌드는 뒤에 `(dev · <커밋>)`이 붙는다. 공식 릴리스에는 붙으면 안 된다.
    $suffix = if ($env:PATCHCRAB_OFFICIAL_RELEASE -eq '1') { '' } else { '( \(dev .+\))?' }
    Assert-That ($LASTEXITCODE -eq 0 -and $shown -match "^pcrab $([regex]::Escape($Version))$suffix$") 'installed pcrab --version' "$shown"

    $app = Start-Process "$home1\patchcrab-desktop.exe" -PassThru
    $deadline = (Get-Date).AddSeconds(60)
    while (-not $app.HasExited -and $app.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 300
        $app.Refresh()
    }
    Assert-That (-not $app.HasExited -and $app.MainWindowHandle -ne 0) 'installed app opens' "title '$($app.MainWindowTitle)'"
    if (-not $app.HasExited) { $app.Kill($true) }
    $app.WaitForExit()

    # 사용자 PATH에 넣고 빼기. 0은 바꿈, 3은 바꿀 것 없음이다.
    $codes = @('has', 'remove', 'add' | ForEach-Object { Invoke-Path $_ })
    Assert-That ((Get-UserPath) -ceq $added -and "$codes" -eq '3 3 0') 'installer-path add' "exit $codes, $(Get-UserPath)"
    $codes = @('has', 'add', 'remove', 'has' | ForEach-Object { Invoke-Path $_ })
    Assert-That ((Get-UserPath) -ceq $seed -and "$codes" -eq '0 3 0 3') 'installer-path remove' "exit $codes, $(Get-UserPath)"

    # 자료를 둔 채 다시 설치
    [void](& "$home1\bin\pcrab.exe" dirs add $env:TEMP)
    Assert-That (Test-Path "$config\config.json") 'installed pcrab saves settings' "exit $LASTEXITCODE"
    $samples = "$data\history.json", "$data\backups\sample-app\bk-20260101000000-000\payload\sample.exe"
    foreach ($file in $samples) {
        New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
        Set-Content $file "{ `"sample`": `"$(Split-Path $file -Leaf)`" }"
    }
    $kept = Get-Files $config, $data
    $code = Invoke-Program $setup '/S'
    Assert-That ($code -eq 0 -and (Get-Files $config, $data) -ceq $kept) 'reinstall keeps data' "exit $code, $(($kept -split "`n").Count - 1) files"
    Assert-That (@(Get-Registrations).Count -eq 1) 'reinstall registers once' "$(Get-Registrations)"

    # 다른 프로그램을 바꾸는 중에는 설치도 제거도 하지 않는다.
    [void](Invoke-Path 'add')
    $installed = Get-Files $home1
    $lock = [IO.File]::Open("$data\run.lock", 'OpenOrCreate', 'ReadWrite', 'ReadWrite,Delete')
    $lock.Lock(0, [long]::MaxValue)
    $codes = @((Invoke-Program $setup '/S'), (Invoke-Program $setup '/P'), (Invoke-Program "$home1\uninstall.exe" "/S _?=$home1"))
    Assert-That (0 -notin $codes -and (Get-Files $home1) -ceq $installed -and (Get-UserPath) -ceq $added -and @(Get-Registrations).Count -eq 1) 'stops while working' "exit $codes"
    $lock.Dispose()
    $lock = $null
    Remove-Item "$data\run.lock"

    # 창 없이 제거
    $kept = Get-Files $config, $data
    Start-Process "$home1\uninstall.exe" '/S' -Wait
    $deadline = (Get-Date).AddSeconds(60)
    while ((Test-Path $home1) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    Assert-That (-not (Test-Path $home1) -and -not (Get-Registrations)) 'silent uninstall' "folder left: $(Test-Path $home1)"
    Assert-That ((Get-UserPath) -ceq $seed) 'uninstall removes only its PATH entry' (Get-UserPath)
    Assert-That ((Get-Files $config, $data) -ceq $kept) 'uninstall keeps data' "$(($kept -split "`n").Count - 1) files"

    # 설치 화면의 PATH 확인란
    $before = Install-WithScreens $false
    Assert-That (-not $before -and (Get-UserPath) -ceq $seed) 'PATH option is off at first' (Get-UserPath)
    $before = Install-WithScreens $true
    Assert-That (-not $before -and (Get-UserPath) -ceq $added) 'PATH option adds the folder' (Get-UserPath)

    # 진행 상황만 표시하는 설치(`/P`)는 같은 버전이면 먼저 제거하고 설치한다. PATH의 선택은 남아야 한다.
    $code = Invoke-Program $setup '/P'
    Assert-That ($code -eq 0 -and (Get-UserPath) -ceq $added) 'passive reinstall keeps the PATH option' "exit $code, $(Get-UserPath)"
    $code = Invoke-Program $setup "/P /UPDATE /D=$home2"
    Assert-That ($code -eq 0 -and (Get-UserPath) -ceq "$seed;$home2\bin") 'a new folder replaces the old PATH entry' "exit $code, $(Get-UserPath)"
    Remove-Leftovers $home1
    [void](Invoke-Program "$home2\uninstall.exe" "/S _?=$home2")
    Remove-Leftovers $home2
    Assert-That ((Get-UserPath) -ceq $seed) 'uninstall from the new folder' (Get-UserPath)

    $before = Install-WithScreens $true
    $before = Install-WithScreens $false
    Assert-That ($before -and (Get-UserPath) -ceq $seed) 'PATH option remembers and removes' (Get-UserPath)
    [void](Install-WithScreens $true)

    # 앱을 닫지 않겠다고 하면 PATH와 자료를 바꾸거나 묻기 전에 멈춘다.
    $app = Start-Process "$home1\patchcrab-desktop.exe" -PassThru
    Start-Sleep -Seconds 5
    $kept = Get-Files $config, $data
    $installed = Get-Files $home1
    $process = Start-Screens "$home1\uninstall.exe" "_?=$home1"
    $page = Wait-Page $process 'option'
    Set-Checked $page.Checks[0] $true
    Send-Button $process $page
    Send-Button $process (Wait-Page $process 'message') 2
    Start-Sleep -Seconds 1
    $page = Get-Page $process
    Save-Screen 'uninstall-stopped' $page.Window
    Assert-That ($page.Kind -eq 'progress' -and -not $app.HasExited -and (Get-UserPath) -ceq $added -and (Get-Files $home1) -ceq $installed) 'stops when the app stays open' "page '$($page.Kind)' $($page.Text), $(Get-UserPath)"
    $process.Kill($true)
    $app.Kill($true)
    $app.WaitForExit()
    $kept = Get-Files $config, $data

    # 자료 삭제 확인란. 한 번 더 물었을 때 아니요를 고르면 남긴다.
    foreach ($answer in 7, 6) {
        if (-not (Test-Path "$home1\patchcrab-desktop.exe")) { [void](Invoke-Program $setup '/S') }
        $process = Start-Screens "$home1\uninstall.exe" "_?=$home1"
        $page = Wait-Page $process 'option'
        Set-Checked $page.Checks[0] $true
        Send-Button $process $page
        Send-Button $process (Wait-Page $process 'message') $answer
        Send-Button $process (Wait-Page $process 'progress')
        Wait-Page $process 'exit'
        $left = (Test-Path $config), (Test-Path $data)
        $ok = if ($answer -eq 7) { (Get-Files $config, $data) -ceq $kept } else { $true -notin $left }
        Assert-That ($ok -and -not (Get-Registrations) -and (Get-UserPath) -ceq $seed) "delete data, answer $(if ($answer -eq 7) { 'no' } else { 'yes' })" "folders left: $left"
        Remove-Leftovers $home1
    }
} catch {
    Save-Screen 'failed'
    Assert-That $false 'installer test' "$_ $($_.ScriptStackTrace)"
} finally {
    if ($lock) { $lock.Dispose() }
    if ($app -and -not $app.HasExited) { $app.Kill($true) }
    Set-UserPath $originalPath
}

Assert-That ((Get-UserPath) -ceq $originalPath) 'PATH restored' 'the value before the test'
$log | Set-Content "$OutDir/installer.txt"
if ($env:GITHUB_STEP_SUMMARY) {
    '```', $log, '```' | Out-File $env:GITHUB_STEP_SUMMARY -Append
}
if ($failures.Count) {
    Write-Host "Failed: $($failures -join ', ')"
    exit 1
}
exit 0
