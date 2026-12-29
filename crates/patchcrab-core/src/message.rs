//! @file message.rs
//! @brief 사용자에게 보일 문장의 코드와 원시 값(화면 · CLI가 언어별 문장으로 바꿈) 및 JSON 호환용 한국어 문장

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// 문장 틀의 `{이름}` 자리를 값으로 바꾼다. 값이 없는 자리는 그대로 남긴다.
pub fn fill(template: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        match tail.find('}').and_then(|end| Some((end, value(&tail[..end])?))) {
            Some((end, text)) => {
                out.push_str(&text);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 코드 이름과 JSON 호환용 한국어 문장을 한 줄에 함께 둔다.
/// 이 문장은 언어 설정과 관계없이 기존 JSON 문장 필드에만 쓰며, 화면 문구는 `locales`에서 정한다.
macro_rules! message_codes {
    ($($(#[$meta:meta])* $name:ident => $compat:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum MessageCode {
            $($(#[$meta])* $name,)+
            /// 다른 버전이 저장한 모르는 코드. 문장 필드를 그대로 보여 준다.
            #[serde(other)]
            Unrecognized,
        }

        impl MessageCode {
            pub const ALL: &'static [MessageCode] = &[$(MessageCode::$name,)+];

            pub fn compat_template(self) -> &'static str {
                match self {
                    $(MessageCode::$name => $compat,)+
                    MessageCode::Unrecognized => "",
                }
            }
        }
    };
}

message_codes! {
    // 공통
    External => "{detail}",
    ErrorIo => "설정·상태 파일 읽기/쓰기 오류: {detail}",
    ErrorJson => "데이터 형식(JSON) 처리 오류: {detail}",
    ErrorInvalidInput => "잘못된 입력: {detail}",
    ErrorNotFound => "프로그램 ID를 찾지 못했습니다: {detail}",
    ErrorCommand => "외부 명령 실행 오류: {detail}",
    ErrorGithub => "GitHub API 오류: {detail}",
    // 상태 판정
    AppIgnored => "무시한 프로그램",
    InstalledVersionUnavailable => "설치된 버전을 확인할 수 없음",
    VersionSkipped => "버전 {version} 건너뜀",
    ReleaseTooRecent => "출시 후 {age}일 경과 (최소 경과일 {min_days}일 미만)",
    GithubReleaseAvailable => "GitHub 새 릴리스 있음",
    GithubReleaseAvailableCached => "GitHub 새 릴리스 있음 (요청 한도 초과로 이전 결과 표시)",
    WingetUpgradeAvailable => "winget 업데이트 있음",
    OwnAppNotUpdated => "{app} 새 버전은 자체 업데이트로 설치합니다.",
    WindowsUpgradeTool => "Windows 자체를 새 버전으로 바꾸는 도구라 업데이트 대상에서 뺐습니다. Windows는 설정의 Windows 업데이트에서 업데이트하세요.",
    WingetNumberingDiffers => "winget에 등록된 {latest} 버전은 {released}에 나와, 설치된 {installed} 버전보다 먼저 나온 것으로 보입니다. 두 번호의 체계가 다를 수 있습니다.",
    WingetVersionDidNotChange => "winget으로 {latest} 버전을 설치했지만 설치된 버전이 바뀌지 않았습니다. winget에 등록된 번호가 이 프로그램의 버전과 다를 수 있습니다.",
    SupersededBySeparate => "새 버전이 따로 설치되어 있습니다: {name} (버전 {version}). 이전 버전을 쓰지 않으면 삭제하세요.",
    InstallFilesMissing => "설치 정보는 남아 있지만 프로그램 파일이 없습니다: {path}. 백신 기록을 확인하고, 쓰지 않으면 정리하세요.",
    UpToDateLastResult => "최신 (요청 한도 초과로 마지막 확인 결과 표시)",
    UpToDate => "최신",
    VersionIncomparable => "버전 비교 불가 ({reason})",
    WingetCandidateVersionUnknown => "설치된 버전 확인 안 됨 (winget 업데이트 후보)",
    GithubReleaseNotChecked => "GitHub 릴리스 확인 필요",
    StrongCandidateFound => "유력한 GitHub 저장소 후보 있음",
    GameLauncherItem => "게임 런처로 설치된 프로그램",
    WingetCheckFailed => "winget 확인 오류: {detail}",
    InstalledVersionUnknown => "설치된 버전 확인 안 됨",
    WingetUpToDate => "winget 기준 최신",
    NoUpdateSource => "연결된 업데이트 출처 없음",
    LocalDebNoSource => "받은 .deb 파일로 설치해 apt가 새 버전을 알 수 없습니다. GitHub 저장소를 연결하면 확인할 수 있습니다.",
    SystemPackageHeld => "새 버전이 있지만 {manager} 설정에서 업데이트를 보류한 프로그램입니다.",
    SystemPackageUnfinished => "설치나 삭제가 중간에 멈춘 패키지입니다. 터미널에서 sudo dpkg --configure -a를 실행하세요. 삭제하던 중이었으면 다시 삭제하세요.",
    SystemPackagePhased => "배포판이 새 버전을 일부 PC부터 나누어 배포하고 있어 이 PC의 차례를 기다립니다.",
    SnapWaitingForClose => "프로그램이 실행 중이라 snap이 미룬 업데이트가 있습니다. 프로그램을 닫으면 업데이트할 수 있습니다.",
    SnapUpdateAvailable => "새 버전이 있습니다. snap이 스스로 업데이트하는 프로그램이라 기다리면 자동으로 설치됩니다.",
    SystemUpdateAvailable => "{manager} 저장소에 새 버전이 있습니다.",
    SystemCheckFailed => "{manager} 저장소에서 새 버전을 확인하지 못했습니다.",
    SystemNotChecked => "{manager} 저장소에서 새 버전을 아직 확인하지 않았습니다.",
    AptIndexMissing => "apt 패키지 목록이 없어 새 버전을 확인하지 못했습니다. 패키지 목록을 새로 받으면 확인할 수 있습니다.",
    SystemUpToDateHeld => "{manager} 저장소의 최신 버전입니다. 업데이트는 보류되어 있습니다.",
    SystemUpToDate => "{manager} 저장소의 최신 버전입니다.",
    WingetIdNotMatched => "확정한 winget ID({package_id})가 설치된 프로그램과 일치하지 않습니다.",
    WingetIdCheckFailed => "확정한 winget ID({package_id})를 조회하지 못했습니다.",
    ReleaseVersionFormatDiffers => "설치된 버전({installed})과 릴리스 버전({latest})의 형식이 달라 비교할 수 없습니다.",
    ExecutableUpToDate => "실행 파일 {name}의 버전({file})이 최신 버전({latest}) 이상이어서 최신으로 판정했습니다. 설치 정보에는 이전 버전({installed})이 남아 있습니다.",
    ExecutableVersionUnclear => "실행 파일 {name}의 버전({file})이 최신 버전({latest})보다 높지만 같은 프로그램의 버전인지 확실하지 않습니다. 설치 정보의 버전은 {installed}입니다. 프로그램에서 버전을 직접 확인하세요.",
    TagPackageRequired => "저장소에 패키지가 {count}개 있어 비교할 패키지를 선택해야 합니다.",
    TagPackageNoRelease => "패키지 {package}의 릴리스를 찾지 못했습니다.",
    WingetIdInvalid => "winget ID는 '게시자.이름' 형식이어야 합니다: {package_id}",
    WingetIdNotLinkable => "이미 winget에 연결되어 있거나 설치 등록 정보가 없어 winget ID를 확정할 수 없습니다: {name}",
    TagPackageInvalid => "패키지 이름 형식이 올바르지 않습니다: {package}",
    TagPackageNeedsRepo => "GitHub 저장소가 연결된 프로그램만 비교할 패키지를 선택할 수 있습니다: {name}",
    ReceivedOnlyDownloads => "다운로드 폴더에 있는 실행 파일만 프로그램 목록에 표시할 수 있습니다: {name}",
    UninstallPlanDrifted => "삭제 계획을 만든 뒤 프로그램이나 파일이 바뀌었습니다. 계획을 다시 확인하세요.",
    UninstallAppRunning => "프로그램이 실행 중이라 삭제하지 않았습니다 ({processes}). 프로그램을 닫은 뒤 다시 시도하세요.",
    UninstallNoMethod => "이 프로그램을 삭제할 방법을 찾지 못했습니다.",
    UninstallBlockedSelf => "{app} 자체는 여기에서 삭제할 수 없습니다.",
    UninstallBlockedReceived => "받은 파일은 앱에서 삭제하지 않습니다. 필요하면 파일 탐색기에서 직접 삭제하세요.",
    UninstallBlockedDriver => "드라이버를 삭제하면 장치가 정상 작동하지 않을 수 있어 삭제를 차단했습니다.",
    UninstallBlockedRuntime => "다른 프로그램이 함께 사용하는 런타임이므로 삭제를 차단했습니다.",
    UninstallBlockedWindows => "Windows 구성 요소이므로 삭제를 차단했습니다.",
    UninstallBlockedNoRemove => "설치 등록 정보에 제거 금지로 표시되어 있습니다.",
    UninstallBlockedFolder => "다른 파일까지 함께 옮겨질 수 있는 폴더라 삭제를 차단했습니다: {path}",
    UninstallBlockedLink => "다른 위치의 파일을 가리키는 링크라 삭제를 차단했습니다. 실제 위치: {path}",
    UninstallSharedFolder => "같은 폴더에 다른 프로그램이 함께 있어 삭제를 차단했습니다: {name}",
    UninstallNoUninstaller => "등록된 제거 프로그램이 없습니다.",
    UninstallUninstallerMissing => "등록된 제거 프로그램 파일을 찾지 못했습니다. Windows 설정의 '설치된 앱'에서 남은 항목을 삭제하세요.",
    UninstallAlreadyGone => "이미 삭제되었거나 다른 위치로 옮겨져 찾지 못했습니다.",
    UninstallToolCommand => "{manager} 도구는 삭제 명령을 복사해 터미널에서 실행하세요.",
    UninstallDone => "삭제된 것을 확인했습니다.",
    UninstallDoneAptConfig => "삭제했습니다. 설정 파일은 남아 있습니다.",
    UninstallDoneWithError => "삭제되었지만 {manager} 명령이 오류로 끝났습니다 (종료 코드 {exit_code}). {detail}",
    UninstallUnfinished => "삭제가 중간에 멈춰 패키지가 일부 남아 있습니다. {detail}",
    UninstallRuntimes => "여러 flatpak 앱이 함께 쓰는 런타임이라 따로 삭제하지 않습니다.",
    UninstallEssential => "배포판이 동작하는 데 필요한 패키지가 함께 지워지므로 삭제하지 않습니다.",
    UninstallSimulationFailed => "apt의 모의 실행에서 삭제할 수 없는 것으로 나왔습니다. {detail}",
    UninstallDoneReboot => "삭제된 것을 확인했습니다. 남은 파일은 PC를 다시 시작하면 정리됩니다.",
    UninstallMovedToRecycleBin => "휴지통으로 옮긴 것을 확인했습니다.",
    UninstallCancelled => "작업이 취소되어 삭제하지 않았습니다.",
    UninstallRebootToFinish => "PC를 다시 시작해야 삭제가 완료됩니다. 아직 목록에 남아 있습니다.",
    UninstallStillListed => "아직 설치되어 있습니다 (종료 코드 {exit_code}). 제거 프로그램 창에서 취소되었거나 삭제에 실패했습니다.",
    UninstallStillRunning => "제거 프로그램이나 관련 프로그램이 아직 실행 중이라 결과를 확인하지 못했습니다. 실행 중인 창은 그대로 두었습니다.",
    NextFinishUninstaller => "삭제를 마친 뒤 업데이트 확인을 실행해 목록에서 사라졌는지 확인하세요.",
    UninstallNotVerified => "삭제 명령은 끝났지만 실제로 삭제되었는지 확인하지 못했습니다: {detail}",
    UninstallRecycleFailed => "휴지통으로 옮기지 못했습니다: {path} (코드 {code})",
    UninstallPartlyMoved => "일부 파일이 아직 남아 있습니다: {path}",
    NextUninstallAgain => "삭제 계획을 다시 만들어 시도하거나, Windows 설정의 '설치된 앱'에서 삭제하세요.",
    RecycleNoBin => "이 드라이브에는 휴지통이 없어 되돌릴 수 없으므로 옮기지 않았습니다.",
    RecycleTurnedOff => "휴지통을 사용하지 않도록 설정되어 있어 옮기지 않았습니다.",
    RecycleTooLarge => "파일 크기가 휴지통 최대 용량보다 커서 옮기지 않았습니다.",
    RecyclePathTooLong => "경로가 260자를 넘어 휴지통으로 옮길 수 없습니다.",
    ReceivedInstaller => "다운로드 폴더에 받은 설치 파일",
    ReceivedCopy => "다른 위치에 설치된 프로그램의 받은 파일",
    // 버전 비교
    InstalledVersionProblem => "설치된 버전 {reason}",
    LatestVersionProblem => "최신 버전 {reason}",
    VersionNoNumbers => "버전에 숫자가 없음",
    VersionNumberOverflow => "버전 숫자가 너무 커서 읽을 수 없음({raw})",
    VersionRevisionUnreadable => "세부 버전 번호를 읽지 못함({raw})",
    VersionNonstandard => "비표준 버전 형식({raw})",
    VersionUpperBound => "상한 범위 표기({raw})",
    VersionUnknown => "버전 미확인",
    VersionEmpty => "버전 값이 비어 있음",
    // 업데이트 구분
    RiskEasy => "영향 작음",
    RiskOneByOne => "영향 보통",
    RiskWhenNeeded => "영향 큼",
    RiskUnknown => "영향 모름",
    RiskUnclassified => "분류 정보 없음",
    RiskGameLauncher => "게임·런처 앱",
    RiskUtility => "단독 유틸리티 앱",
    RiskMedia => "미디어·뷰어·편집 앱",
    RiskMessenger => "메신저·클라이언트 앱",
    RiskBrowser => "독립 웹 브라우저",
    RiskDataManager => "데이터·설정 관리 앱",
    RiskCloudSync => "클라우드 동기화 앱",
    RiskPasswordManager => "비밀번호·인증 관리 앱",
    RiskBroadcastTool => "방송·녹화·제작 도구",
    RiskBroadcastPlugin => "방송·녹화 플러그인",
    RiskMediaCli => "미디어 변환·공용 CLI 도구",
    RiskLanguageRuntime => "런타임·언어 환경",
    RiskSystemRuntime => "시스템 런타임 패키지",
    RiskSystemComponent => "시스템 구성 요소",
    RiskNetworkService => "네트워크 시스템 서비스",
    RiskRemoteAccess => "원격 접속 서비스",
    RiskSecurityFilter => "보안·네트워크 필터",
    RiskVpn => "네트워크·VPN 서비스",
    RiskVirtualization => "가상화·하위 시스템",
    RiskHardwareControl => "하드웨어·장치 제어",
    RiskDeviceDriver => "장치 드라이버",
    RiskDriverTool => "드라이버 관리 도구",
    RiskGraphicsDriver => "그래픽 드라이버",
    RiskGraphicsSoftware => "그래픽 시스템 소프트웨어",
    RiskZeroMinorVersion => "0.x 부 버전 변경: 0.{from} → 0.{to}",
    RiskMajorVersion => "주 버전 변경: {from} → {to}",
    RiskDevTool => "개발 도구",
    RiskRemovesFirst => "기존 버전을 먼저 지우는 업데이트 · 실패하면 프로그램이 없어질 수 있음",
    RiskMayRemoveFirst => "기존 버전을 먼저 지울 수 있는 업데이트 · 실패하면 프로그램이 없어질 수 있음",
    RiskUserSet => "직접 지정 (자동 판정: {tier})",
    // 설치 구분 · 저장소 후보
    InstallGeneric => "설치됨",
    InstallSystem => "모든 사용자용",
    InstallUser => "현재 사용자용",
    ScopeAllUsers => "모든 사용자용",
    ScopeCurrentUser => "현재 사용자용",
    InstallPortable => "무설치",
    InstallPortableFolder => "무설치 · {folder}",
    InstallWithExtra => "{base} · {extra}",
    MatchQuerySimilar => "검색어와 비슷함",
    MatchNamePartial => "저장소 이름 부분 일치",
    MatchNameOnly => "저장소 이름만 일치 (게시자·설치된 버전 불일치)",
    MatchNameVersionHistory => "저장소 이름·설치된 버전 이력 일치",
    MatchNamePublisher => "저장소 이름·게시자 일치",
    MatchNamePublisherVersion => "저장소 이름·게시자·설치된 버전 일치",
    MatchNameNoRelease => "저장소 이름은 일치하지만 릴리스 없음",
    MatchArchived => "보관 처리된 저장소",
    // 목록 · 확인 · 등록
    #[serde(alias = "update_scan_required")]
    #[serde(alias = "desktop_check_required")]
    ScanRequired => "먼저 scan 또는 check를 실행하세요.",
    InventoryMissing => "저장된 프로그램 목록이 없습니다.",
    InventoryUpdateFailed => "프로그램 목록을 갱신하지 못했습니다.",
    NothingToLink => "연결할 항목이 없습니다.",
    RepoFormatInvalid => "저장소 형식은 owner/repo여야 합니다: {repo}",
    RegisterFailed => "프로그램을 직접 등록하지 못했습니다.",
    UnregisterManualOnly => "직접 등록한 무설치 프로그램만 등록을 해제할 수 있습니다.",
    NoteTooLong => "메모는 {max}자까지만 저장할 수 있습니다 (현재 {count}자).",
    PathNotFound => "경로를 찾을 수 없습니다: {path}",
    RegisterExeOrFolderOnly => "실행 파일(.exe) 또는 폴더만 직접 등록할 수 있습니다.",
    FolderHasNoExe => "폴더에서 실행 파일(.exe)을 찾지 못했습니다: {path}",
    AsyncTaskFailed => "백그라운드 작업 실행에 실패했습니다: {detail}",
    RateLimitKeptPrevious => "GitHub 요청 한도에 도달해 일부 프로그램을 확인하지 못했습니다. 한 시간 뒤에 다시 확인하면 남은 것부터 확인합니다. GitHub에 로그인하지 않았다면 gh auth login으로 로그인하세요. 시간당 한도가 60번에서 5,000번으로 늘어납니다.",
    OriginSaveFailed => "출처 기록을 저장하지 못했습니다: {detail}",
    OriginRecordsBackupFailed => "손상된 출처 기록 파일을 백업하지 못해 덮어쓰지 않았습니다: {detail}",
    OriginRecordsCorrupt => "출처 기록 파일이 손상되어 {backup_name} 파일로 백업한 뒤 새로 시작합니다 ({detail}).",
    OriginRecordsReadFailed => "출처 기록 파일을 읽지 못해 기존 파일을 유지하고 저장을 건너뛰었습니다: {detail}",
    OriginRecordsUnreadable => "출처 기록 파일(origin-records.json)을 읽지 못했습니다: {detail}",
    // 진행 표시
    ProgressSuggestWait => "검색 요청 한도 초기화 대기 중... ({seconds}초 남음)",
    ProgressSuggest => "{current}/{total} 검색 중: {name}",
    ProgressSecurity => "npm · PyPI 최신 버전과 보안 자료를 확인하는 중...",
    ProgressCheckingRepos => "GitHub 저장소 {count}개를 확인하는 중...",
    ProgressAnonymous => "GitHub 로그인 없이 확인합니다 (요청 한도가 낮음).",
    ProgressTokenUsed => "GitHub 인증 토큰을 파일에 저장하지 않고 메모리에서만 사용합니다 (gh auth token).",
    ProgressListing => "설치된 프로그램 목록을 불러오는 중...",
    ProgressInstallerOpen => "설치 파일을 실행하는 중... (취소 불가)",
    ProgressReplace => "새 파일로 교체하는 중... (취소 불가)",
    ProgressBackup => "기존 폴더를 백업하는 중...",
    ProgressVerify => "파일 해시와 서명을 검증하는 중...",
    ProgressDownload => "{file} 다운로드 중...",
    ProgressDownloadRetry => "{file} 다운로드를 {seconds}초 뒤에 다시 시도합니다 ({attempt}/{max}회). {reason}",
    ProgressPostVerify => "설치된 버전을 다시 확인하는 중...",
    ProgressWingetPrepare => "winget에서 {package_id} 설치 파일을 찾는 중...",
    ProgressWingetDownload => "winget으로 {package_id} 다운로드 중...",
    ProgressWingetDownloadSlow => "{package_id} 다운로드가 {seconds}초째 거의 진행되지 않습니다. 기다리거나 취소할 수 있습니다.",
    ProgressWingetRun => "winget으로 {package_id} 업데이트를 실행하는 중... (취소 불가)",
    ProgressWaitPrompt => "응답을 기다리는 중... Windows 확인 창이 있는지 확인하세요.",
    ProgressWaitLeftover => "제거 프로그램이나 설치 프로그램이 끝나기를 기다리는 중...",
    ProgressClosing => "{name} 닫기를 요청하고 기다리는 중...",
    ProgressStopServices => "서비스를 멈추는 중: {services}",
    ProgressStartServices => "서비스를 다시 켜는 중: {services}",
    ProgressCloseAnswer => "{name} 창의 대답을 기다리는 중... 열려 있는 창에서 저장 여부를 선택하세요.",
    ProgressRefresh => "프로그램 목록을 다시 읽는 중...",
    InterruptedStillRunning => "앱이 꺼진 뒤에도 설치 또는 제거 프로그램이 실행 중입니다. 끝난 뒤 앱을 다시 열면 결과를 확인합니다.",
    InterruptedServicesStopped => "{reason} 업데이트하느라 멈춘 서비스가 켜져 있지 않습니다({services}). PC를 다시 시작하면 자동으로 켜지며, 켜지지 않으면 서비스 관리 화면에서 직접 켜세요.",
    InterruptedBeforeApply => "준비하는 도중에 앱이 꺼졌습니다. 설치나 삭제는 시작되지 않았습니다.",
    InterruptedDone => "업데이트 도중에 앱이 꺼졌지만 새 버전이 설치되어 있습니다.",
    InterruptedRemoved => "업데이트 도중에 앱이 꺼졌고, 지금은 프로그램이 삭제되어 있습니다.",
    InterruptedUpdate => "업데이트 도중에 앱이 꺼져 새 버전이 설치되었는지 확인하지 못했습니다.",
    InterruptedUninstalled => "삭제 도중에 앱이 꺼졌지만 프로그램은 삭제되었습니다.",
    InterruptedUninstall => "삭제 도중에 앱이 꺼졌고, 프로그램이 아직 남아 있거나 확인되지 않습니다.",
    InterruptedRollback => "되돌리는 도중에 앱이 꺼져 이전 버전으로 돌아갔는지 확인하지 못했습니다.",
    ProgressPreflight => "업데이트 계획과 실행 조건을 확인하는 중...",
    // winget 조회
    WingetExitCode => "종료 코드 {code}: {detail}",
    WingetExitCodeOnly => "종료 코드 {code}",
    WingetLaunchFailed => "winget을 실행하지 못했습니다({exe}): {detail}",
    WingetNotInstalled => "이 PC에 winget이 없어 winget에 등록된 프로그램의 업데이트를 확인하지 못했습니다. 다른 출처의 프로그램은 그대로 확인합니다. winget은 Microsoft Store의 '앱 설치 관리자'를 설치하면 쓸 수 있습니다.",
    WingetUpgradeListFailed => "winget 업데이트 목록을 조회하지 못했습니다: {detail}",
    WingetListFailed => "winget 설치 목록을 조회하지 못했습니다: {detail}",
    WingetUpgradesMissing => "winget 업데이트 목록에서 'Available Upgrades' 항목을 읽지 못했습니다.",
    WingetFieldsMissing => "winget 상세 정보 형식이 예상과 달라 기준 항목을 찾지 못했습니다.",
    WingetHeaderMissing => "winget 출력 형식이 예상과 달라 목록 머리글을 찾지 못했습니다.",
    WingetBothFailed => "{first} | {second}",
    // GitHub 조회
    GithubApiHttpsOnly => "GitHub API 주소는 https://만 허용합니다.",
    GithubRateLimitedReset => "GitHub 요청 한도를 초과했습니다 (초기화: {reset_at}).",
    GithubRateLimited => "GitHub 요청 한도를 초과했습니다.",
    SearchRateLimitedReset => "GitHub 검색 요청 한도를 초과했습니다 (초기화: {reset_at}).",
    SearchRateLimited => "GitHub 검색 요청 한도를 초과했습니다.",
    HttpClientFailed => "네트워크 연결을 준비하지 못했습니다: {detail}",
    UrlInvalid => "올바르지 않은 주소입니다: {detail}",
    UrlHttpsOnly => "보안상 https:// 주소만 허용합니다.",
    RedirectLocationMissingStatus => "이동할 주소(리다이렉트) 정보가 없습니다 ({status}).",
    RedirectLocationMissing => "이동할 주소(리다이렉트) 정보가 없습니다.",
    RedirectUrlInvalid => "이동할 주소(리다이렉트)가 올바르지 않습니다: {detail}",
    RedirectLimit => "주소 이동(리다이렉트) 횟수를 초과했습니다.",
    RepoResponseUnreadable => "저장소 정보를 읽지 못했습니다: {detail}",
    RepoNotFound => "저장소를 찾지 못했습니다 (HTTP 404).",
    ReleaseResponseUnreadable => "릴리스 정보를 읽지 못했습니다: {detail}",
    ReleaseListUnreadable => "릴리스 목록을 읽지 못했습니다: {detail}",
    SearchResponseUnreadable => "검색 결과를 읽지 못했습니다: {detail}",
    TagReleaseUnreadable => "태그 릴리스 정보를 읽지 못했습니다: {detail}",
    ChecksumHttpError => "체크섬 파일을 불러오지 못했습니다 (HTTP {status}).",
    ChecksumTooLarge => "체크섬 파일 크기가 허용 한도를 초과했습니다.",
    ChecksumEncodingInvalid => "체크섬 파일의 문자 형식을 읽을 수 없습니다.",
    ChecksumRedirectLimit => "체크섬 파일 다운로드 중 주소 이동 횟수를 초과했습니다.",
    RateLimitedShowingLast => "GitHub 요청 한도를 초과해 마지막 확인 결과를 표시합니다.",
    RateLimitedNoCache => "GitHub 요청 한도를 초과했습니다 (이전 확인 결과 없음).",
    ErrorShowingCache => "{detail} (마지막 확인 결과 표시)",
    HttpStatus => "HTTP {status}",
    // 배포 파일
    AssetGenericWindows => "일반 Windows용 파일",
    AssetX64OnArm64 => "x64 · ARM64용 파일 없음",
    AssetMsiInstaller => "MSI 설치 파일",
    AssetInstaller => "설치 파일",
    AssetExecutable => "실행 파일",
    AssetMsiDiffersExe => "MSI 설치 파일 · 현재 EXE와 다름",
    AssetInstallerSameFormat => "설치 파일 · 현재 형식 일치",
    AssetExecutableDiffersMsi => "실행 파일 · 현재 MSI와 다름",
    AssetExeDiffersMsi => "EXE 설치 파일 · 현재 MSI와 다름",
    AssetMsiSameFormat => "MSI 설치 파일 · 현재 형식 일치",
    AssetSingleExe => "단일 실행 파일",
    AssetPortableArchive => "무설치 압축 파일",
    AssetInstallerZip => "ZIP 안의 설치 파일 · 하나뿐인지 받은 뒤 확인",
    InstallerMsiOverExe => "지금은 EXE 설치 파일로 설치되어 있는데 MSI 파일이 선택되었습니다. 설치 형식이 달라 프로그램이 두 개로 중복 설치될 수 있습니다.",
    AssetScopeDiffers => "선택한 파일은 {file_scope}이고 지금 프로그램은 {scope}입니다. 실행하면 기존 프로그램은 그대로 두고 하나 더 설치할 수 있습니다.",
    AdminScopeUncertain => "관리자 권한으로 실행 중이라, 현재 사용자용인 이 프로그램이 모든 사용자용으로 하나 더 설치될 수 있습니다. 앱을 닫고 일반 권한으로 다시 연 뒤 업데이트하세요.",
    WingetScopeUncertain => "새 버전에는 {scope}으로 정해진 설치 파일이 없고 다른 범위의 설치 파일이 있어, 설치 범위가 바뀌거나 하나 더 설치될 수 있습니다.",
    InstallerExeOverMsi => "지금은 MSI로 설치되어 있는데 EXE 파일이 선택되었습니다. 설치 형식이 달라 프로그램이 두 개로 중복 설치될 수 있습니다.",
    AssetVersionMismatch => "배포 파일 버전({asset_version})이 릴리스 버전({release_version})과 다릅니다. 파일 내용을 확인한 뒤 진행하세요.",
    AssetNotNewer => "배포 파일 버전({asset_version})이 설치된 버전({installed_version}) 이하입니다. 새 버전 파일이 올라오지 않았으므로 실행을 차단했습니다.",
    AssetVersionMismatchShort => "배포 파일 버전이 릴리스 버전과 다릅니다.",
    AssetNotNewerShort => "배포 파일 버전이 설치된 버전 이하입니다.",
    AssetNotRunnable => "선택한 파일은 직접 실행할 수 없는 형식입니다.",
    AssetStateNotRunnable => "이 배포 파일은 현재 실행할 수 없는 상태입니다.",
    AssetNotRunnableDownload => "선택한 파일은 직접 실행할 수 없는 형식입니다. 릴리스 페이지에서 직접 받아 설치하세요.",
    AssetNotFound => "지정한 배포 파일을 찾지 못했습니다: {file}",
    ReleaseUnread => "GitHub 릴리스를 읽지 못해 배포 파일이 있는지 알 수 없습니다. {reason}",
    OnlyArchivesDownload => "직접 실행할 수 있는 설치 파일(.exe/.msi)이 없고 압축 파일만 제공됩니다. 릴리스 페이지에서 직접 받아 설치하세요.",
    NoWindowsAssetCheck => "받을 수 있는 Windows 배포 파일이 없습니다. 릴리스 페이지에서 직접 확인하세요.",
    NoWindowsAsset => "받을 수 있는 Windows 배포 파일이 없습니다.",
    NoLinuxAsset => "이 PC에서 쓸 수 있는 Linux 배포 파일이 없습니다. 릴리스 페이지에서 직접 확인하세요.",
    OtherFormatsOnly => "지금 설치된 형식과 같은 배포 파일이 없습니다. 릴리스 페이지에서 다른 형식의 파일을 확인하세요.",
    ChecksumWingetManifest => "winget 패키지 정보 해시 검증",
    ChecksumGithubDigest => "GitHub 릴리스 제공 해시(SHA-256)",
    ChecksumMissingConfirm => "SHA-256 검증 정보를 찾지 못했습니다. 진행하려면 따로 확인해야 합니다.",
    LocallyModified => "설치된 실행 파일이 같은 버전의 공식 배포 파일과 다릅니다. 직접 수정한 프로그램이라면 덮어쓰기 방지를 설정하세요.",
    OwnerChange => "{from} → {to}",
    OwnerChangeReplaced => "{repo}: 저장소를 지우고 같은 이름으로 다시 만든 것으로 보입니다.",
    OwnerPrevious => "이전 소유자",
    // 계획 · 되돌리기
    PlanNotFound => "업데이트 계획을 찾지 못했습니다: {plan_id}",
    ToolUpdateUnavailable => "새 버전이 없거나 공개 저장소에서 설치한 도구가 아니어서 앱에서 업데이트할 수 없습니다: {name}",
    SystemHeldFor => "{name}: {manager} 설정에서 업데이트를 보류한 프로그램입니다. 보류를 풀면 업데이트할 수 있습니다.",
    SystemNoUpdateFor => "{name}: {manager} 저장소에 새 버전이 없습니다.",
    SystemUnfinishedFor => "{name}: 설치나 삭제가 중간에 멈춘 패키지입니다. 터미널에서 sudo dpkg --configure -a를 실행한 뒤 다시 확인하세요.",
    ToolManagerMissing => "환경 변수(PATH)에서 {manager} 명령을 찾지 못했습니다.",
    ToolLaunchFailed => "{manager} 명령을 실행하지 못했습니다: {detail}",
    ToolListFailed => "{manager} 도구 목록을 다시 불러오지 못했습니다.",
    ToolAdminRequired => "설치 위치를 변경하려면 관리자 권한이 필요합니다.",
    PortableAdminRequired => "프로그램이 있는 위치에 쓸 수 없어 교체하지 않습니다. 관리자 권한으로 직접 교체하거나 사용자 폴더로 옮긴 뒤 다시 확인하세요.",
    NextReopenAsAdmin => "앱을 관리자 권한으로 다시 실행하거나, 명령을 복사해 관리자 터미널에서 실행하세요.",
    ChecksumPackageIndex => "{manager} 저장소의 체크섬",
    ProgressToolRun => "{manager} 설치 명령을 실행하는 중... ({name} {version})",
    ProgressSystemRun => "{manager} 업데이트 중: {name}",
    ProgressSystemRunMany => "{manager} 업데이트 중: 프로그램 {count}개",
    ResultToolMissing => "설치 위치에서 해당 도구를 찾지 못했습니다.",
    ResultToolChanged => "계획을 만든 뒤 설치된 버전이나 설치 방식이 바뀌었습니다.",
    ResultToolFailed => "설치 명령이 실패했습니다 (종료 코드 {exit_code}). 다시 확인한 버전은 {installed}입니다. {detail}",
    ResultToolGone => "설치 명령이 실패했고 해당 도구를 찾지 못했습니다 (종료 코드 {exit_code}). {detail}",
    NextToolRetry => "네트워크와 권한을 확인한 뒤 다시 시도하거나, 명령을 복사해 터미널에서 실행하세요.",
    RollbackToolChanged => "업데이트한 뒤 버전이 다시 바뀌어 되돌릴 수 없습니다 (설치된 버전: {installed}, 업데이트한 버전: {updated}).",
    RollbackToolFailed => "이전 버전을 다시 설치하지 못했습니다 (설치된 버전: {installed}). {detail}",
    NoUpdateSourceFor => "연결된 업데이트 출처가 없습니다: {name}",
    SelectAtLeastOne => "업데이트할 프로그램을 1개 이상 선택하세요.",
    UserPortableAdminBlocked => "현재 사용자용으로 설치한 무설치(winget) 프로그램은 관리자 권한으로 업데이트할 수 없습니다. 앱을 닫고 일반 권한으로 다시 열거나 이번 업데이트에서 제외하세요.",
    UserPortableAdminRefused => "현재 사용자용으로 설치한 무설치(winget) 프로그램은 관리자 권한으로 업데이트할 수 없습니다.",
    OtherAccountBlocked => "로그인한 사용자와 다른 계정으로 실행 중입니다. 현재 사용자용이거나 설치 범위를 확인하지 못한 프로그램은 다른 계정에 설치될 수 있어 업데이트하지 않습니다.",
    ElevationProhibitedBlocked => "관리자 권한에서 설치하지 않도록 지정된 프로그램이라, 관리자 권한으로 실행 중인 지금은 업데이트할 수 없습니다.",
    ScopeUnsupportedBlocked => "지금은 {scope}으로 설치되어 있는데 새 버전에는 {scope} 설치 파일이 없어 winget으로 업데이트할 수 없습니다.",
    ScopeAmbiguousBlocked => "모든 사용자용과 현재 사용자용이 모두 설치되어 있는데, 새 버전의 패키지 정보만으로는 어느 쪽이 업데이트될지 정할 수 없습니다.",
    WingetUpgradeDeniedPlan => "패키지 정보에 winget으로 업데이트하지 않도록 지정되어 있어 여기서는 업데이트할 수 없습니다.",
    WingetPackageNotFoundPlan => "winget이 업데이트 명령에서 이 프로그램을 찾지 못합니다. 실행해도 0x8A150014 오류로 끝나므로 제외했습니다.",
    BackupAlreadyUsed => "이미 되돌리기를 완료한 백업입니다: {backup_id}",
    NoBackupFor => "되돌릴 백업이 없습니다: {app_id}",
    BackupOrderRequired => "파일이 섞이지 않도록 가장 최근 백업({backup_id})부터 차례대로 되돌려야 합니다.",
    StoredBackupNotFound => "백업이 없습니다: {backup_id}",
    BackupNotFound => "되돌릴 백업을 찾지 못했습니다: {backup_id}",
    RollbackHistoryFailed => "되돌리기는 완료되었지만 기록 저장에 실패했습니다: {detail}",
    RolledBack => "백업을 사용해 이전 버전으로 되돌렸습니다.",
    RollbackRestoreFailed => "되돌리기에 실패했고 직전 상태로도 복원하지 못했습니다: {detail} / 복원 오류: {guard_detail} / 백업 위치: {backup_path} / 직전 상태 위치: {guard_path}",
    RollbackRestored => "되돌리기 도중 실패하여 되돌리기 전 상태로 복원했습니다: {detail}",
    RollbackAppRunning => "프로그램이 실행 중이라 되돌릴 수 없습니다: {processes}. 직접 닫은 뒤 다시 시도하세요.",
    RollbackLocationDiffers => "백업 대상 위치({backup_path})가 현재 프로그램 위치({app_path})와 달라 되돌리기를 차단했습니다.",
    RollbackLocationUnknown => "현재 프로그램 설치 위치를 확인할 수 없어 되돌리기를 중단했습니다.",
    HistoryCorruptPreserved => "기존 기록 파일이 손상되어 따로 보관했습니다: {path}",
    HistorySaveFailed => "업데이트는 완료되었지만 기록을 저장하지 못했습니다: {detail}",
    RefreshFailed => "프로그램 목록을 다시 읽지 못했습니다. 업데이트 확인을 실행해 목록을 갱신하세요: {detail}",
    ReopenFailed => "실행 파일을 찾지 못해 다시 열지 못했습니다. 시작 메뉴에서 직접 여세요.",
    ReopenNotStarted => "프로그램을 다시 열지 못했습니다. 시작 메뉴에서 직접 여세요. (명령: {command})",
    DiagnosticsWriteFailed => "진단 파일을 저장하지 못했습니다: {detail}",
    DiagnosticsNeedZip => "진단 파일의 이름은 .zip으로 끝나야 합니다.",
    #[serde(alias = "desktop_change_running")]
    AnotherRunActive => "다른 {app} 창이나 명령에서 업데이트, 삭제, 되돌리기를 실행 중입니다. 끝난 뒤 다시 시도하세요.",
    AdminPlanChanged => "확인한 뒤 업데이트 계획이나 프로그램 목록이 바뀌어 관리자 권한으로 실행하지 않았습니다. 업데이트를 다시 준비하세요.",
    AdminRunDeclined => "관리자 권한 요청을 거절해 실행하지 않았습니다. 바뀐 것은 없습니다.",
    AdminRunNotStarted => "관리자 권한으로 시작하지 못했습니다: {detail}",
    AdminRunNotElevated => "관리자 권한이 없는 상태로 시작되어 실행하지 않았습니다. 바뀐 것은 없습니다.",
    AdminRunLost => "관리자 권한으로 실행한 작업이 결과를 남기지 않고 끝났습니다. 기록과 설치된 버전을 확인하세요.",
    VersionRecordFailed => "적용된 버전 기록을 저장하지 못했습니다: {detail}",
    // 업데이트 결과
    ResultUpdateFailed => "업데이트에 실패했습니다 (종료 코드 {exit_code}).",
    ResultInstallNotFinished => "설치가 완료되지 않았습니다. 취소되었거나 실패했습니다 (종료 코드 {exit_code}).",
    ResultVersionNotConfirmed => "실행은 끝났지만 새 버전이 설치되었는지 확인하지 못했습니다.",
    ResultVersionConfirmed => "새 버전이 설치된 것을 확인했습니다.",
    ResultRebootToFinish => "업데이트를 마쳤지만 적용하려면 PC를 다시 시작해야 합니다.",
    ResultHashMismatch => "실행 파일에 버전 정보가 없고, 설치된 기본 실행 파일의 해시(SHA-256)도 배포 파일과 달라 업데이트를 확정하지 못했습니다.",
    ResultHashConfirmed => "실행 파일에 버전 정보가 없지만, 검증된 배포 파일과 기본 실행 파일의 해시(SHA-256)가 일치해 업데이트를 확인했습니다.",
    ResultNoVersionNoChecksum => "실행 파일에 버전 정보가 없고 배포 파일의 해시 검증 정보도 없어 새 버전 적용을 자동으로 확정하지 못했습니다.",
    ResultInstallCancelled => "설치 또는 관리자 권한 요청이 취소되었습니다.",
    ResultFormatNotRunnable => "실행할 수 없는 파일 형식입니다.",
    ResultReplaceRestoreFailed => "파일 교체에 실패했고 자동 복원도 실패했습니다: {cause} (복원 오류: {restore_error})",
    ResultReplacePrecheckFailed => "파일 교체를 준비하지 못했습니다 (기존 파일 변경 없음): {cause}",
    ResultCancelledBeforeReplace => "파일을 교체하기 직전에 작업이 취소되었습니다.",
    ResultBackupFailed => "백업을 만들지 못했습니다: {detail}",
    ResultExeNameUnknown => "교체할 기존 실행 파일 이름을 확인할 수 없어 단일 실행 파일 교체를 중단했습니다.",
    ResultArchiveSignerChanged => "압축 파일 안의 실행 파일 서명자가 기존 프로그램과 다르거나 서명이 사라졌습니다.",
    ResultNotForThisPc => "받은 파일이 이 PC에서 실행할 수 있는 프로그램이 아니어서 교체하지 않았습니다.",
    ResultPortablePathUnknown => "무설치 프로그램 경로를 확인할 수 없습니다.",
    ResultCancelledBeforeApply => "적용하기 전에 작업이 취소되었습니다.",
    ResultSignerChanged => "새 배포 파일의 서명자가 기존 프로그램과 다르거나 서명이 사라졌습니다.",
    ResultNoAssetToDownload => "다운로드할 배포 파일이 없습니다.",
    ResultDiskSpaceLow => "{drive} 드라이브의 여유 공간이 부족해 다운로드하지 않았습니다 (필요 약 {required_mb} MB, 남은 공간 {free_mb} MB).",
    ResultWingetFailed => "winget 업데이트에 실패했습니다 (종료 코드 {exit_code} / 0x{code}).",
    ResultWingetExplained => "{reason} (종료 코드 0x{code})",
    ResultWingetExplainedInstaller => "{reason} (설치 파일의 종료 코드 {installer_code}, winget 종료 코드 0x{code})",
    WingetMaybeOtherLanguage => "{reason} 새 버전의 설치 파일은 언어가 정해져 있어({locales}), 설치된 언어와 달라서일 수 있습니다.",
    ResultUninstallsPrevious => "기존 버전을 먼저 지우고 새 버전을 설치하는 업데이트라 따로 확인해야 합니다.",
    ResultDriverUpdate => "드라이버를 바꾸는 업데이트라 따로 확인해야 합니다. 실패하면 드라이버가 없어져 장치가 동작하지 않을 수 있습니다.",
    DriverDeletePending => "이전 드라이버의 삭제가 예약되어 있어 PC를 다시 시작해야 설치할 수 있습니다({drivers}).",
    ResultDriverDeletePending => "{reason} 이전 드라이버의 삭제가 예약되어 있어, PC를 다시 시작하기 전에는 다시 설치할 수 없습니다({drivers}).",
    ResultDriverNeedsRestart => "새 버전을 설치했지만 새 드라이버는 PC를 다시 시작해야 적용됩니다.",
    ResultLocaleDiffers => "새 버전에는 지금 설치된 언어({installed})의 설치 파일이 없습니다. 업데이트하면 언어가 {new} 버전으로 바뀌므로 따로 확인해야 합니다.",
    PortableFileModified => "설치한 뒤 {file} 파일이 바뀌었습니다. 프로그램이 스스로 업데이트했을 수 있으며, 덮어쓰려면 따로 확인해야 합니다.",
    PortableFileModifiedVersion => "설치한 뒤 {file} 파일이 바뀌었습니다(지금 파일의 버전: {version}). 프로그램이 스스로 업데이트했을 수 있으며, 덮어쓰려면 따로 확인해야 합니다.",
    ResultServiceRunning => "업데이트하는 동안 이 프로그램의 서비스를 멈춰야 해서 따로 확인해야 합니다({services}).",
    ServiceStopFailed => "서비스를 멈추지 못해 업데이트하지 않았습니다: {name} (Windows 오류 {code})",
    ServiceRestartsItself => "멈춘 서비스가 스스로 다시 켜져 업데이트하지 않았습니다: {name}",
    ServiceStillRunning => "서비스를 멈춘 뒤에도 그 프로세스가 끝나지 않아 업데이트하지 않았습니다: {name}",
    ServiceNotRestored => "멈춘 서비스를 다시 켜지 못했습니다: {name}. PC를 다시 시작하거나 관리자 터미널에서 sc start {service}를 실행하세요. (Windows 오류 {code})",
    ServiceNotInNewVersion => "새 버전에는 멈춘 서비스가 없어 다시 켜지 않았습니다: {name}",
    ServiceMissing => "멈춘 서비스의 등록이 없어져 다시 켜지 못했습니다: {name}. 프로그램이 정상으로 실행되는지 확인하고, 안 되면 다시 설치하세요.",
    ResultScopeDiffers => "설치 범위가 바뀌거나 하나 더 설치될 수 있어 실행하지 않았습니다.",
    ScopeMoved => "설치 범위가 {from}에서 {to}으로 바뀌었습니다.",
    ScopeAdded => "{from} 프로그램은 그대로 있고 {to} 프로그램이 하나 더 설치되었습니다. 쓰지 않는 쪽을 삭제하세요.",
    ResultAppRemoved => "업데이트에 실패했고 프로그램이 삭제되었습니다. {reason}",
    ResultFailedButInstalled => "winget은 실패로 끝났지만 새 버전({version})이 설치되어 있습니다. {reason}",
    ResultLeftoverRunning => "제거 프로그램이나 설치 프로그램이 아직 실행 중이라 설치 상태를 확인하지 못했습니다. {reason}",
    ResultInstalledOwnVersion => "설치했습니다. 프로그램에 적힌 버전은 {own_version}입니다.",
    ResultInstallerSaysOldVersion => "받은 설치 파일 자체에 이전 버전({file_version})이 적혀 있습니다. 설치는 끝났지만 {target} 버전으로 표시되지 않습니다.",
    WingetInstallerFailed => "설치 파일이 오류로 끝났습니다.",
    WingetDownloadFailed => "설치 파일을 내려받지 못했습니다.",
    WingetNoApplicableInstaller => "이 PC에 맞는 설치 파일이 없습니다.",
    WingetHashMismatch => "내려받은 설치 파일의 해시가 winget 패키지 정보와 다릅니다.",
    WingetPackageNotFound => "winget이 업데이트할 패키지를 찾지 못했습니다.",
    WingetAdminRequired => "관리자 권한이 필요한 작업입니다.",
    WingetUpdateNotApplicable => "winget이 이 프로그램에 적용할 업데이트를 찾지 못했습니다.",
    WingetSecurityCheckFailed => "설치 파일이 보안 검사를 통과하지 못했습니다.",
    WingetDownloadSizeMismatch => "내려받은 파일의 크기가 서버가 알린 크기와 다릅니다.",
    WingetUninstallFailed => "기존 버전의 제거 프로그램이 오류로 끝났습니다.",
    WingetBlockedByPolicy => "이 PC의 정책이 winget 사용을 막고 있습니다.",
    WingetSourceOpenFailed => "winget 패키지 목록을 열지 못했습니다.",
    WingetMsiFailed => "MSI 설치가 실패했습니다.",
    WingetNotNewer => "winget의 버전이 설치된 버전보다 높지 않습니다.",
    WingetInstalledVersionUnknown => "winget이 설치된 버전을 알지 못해 업데이트하지 않았습니다.",
    WingetPortableInstallFailed => "무설치 프로그램의 파일을 설치하지 못했습니다.",
    WingetPortableUninstallFailed => "winget이 기존 무설치 프로그램의 파일을 지우지 못했습니다. 설치한 뒤 파일이 바뀌었을 때도 이 오류가 납니다.",
    WingetPinned => "winget에서 이 프로그램의 버전이 고정되어 있습니다.",
    WingetServiceUnavailable => "winget 서비스가 응답하지 않습니다.",
    WingetDependencyMissing => "필요한 다른 프로그램이나 구성 요소가 없습니다.",
    WingetDiskFull => "디스크 공간이 부족합니다.",
    WingetOutOfMemory => "메모리가 부족해 설치하지 못했습니다.",
    WingetNoNetwork => "설치에 필요한 네트워크에 연결하지 못했습니다.",
    WingetContactSupport => "설치 파일이 제작자에게 문의해야 하는 오류를 알렸습니다.",
    WingetOtherVersionInstalled => "다른 버전이 이미 설치되어 있습니다.",
    WingetHigherVersionInstalled => "더 높은 버전이 이미 설치되어 있습니다.",
    WingetSystemNotSupported => "이 PC의 시스템에서 지원하지 않는 버전입니다.",
    WingetUpgradeDenied => "패키지 정보에 winget으로 업데이트하지 않도록 지정되어 있습니다.",
    WingetInstallerCustomError => "설치 파일이 자체 오류를 알렸습니다.",
    WingetAccessDenied => "접근 권한이 없습니다.",
    WingetPackageConflict => "다른 패키지와 충돌하거나 필요한 패키지가 없습니다.",
    WingetPackageNotRegistered => "Windows가 패키지를 등록하지 못했습니다.",
    WingetPackagedServiceNeedsAdmin => "패키지에 Windows 서비스가 들어 있어 관리자 권한이 필요합니다.",
    AdminRequiredByPackage => "이 설치 파일은 관리자 권한으로 실행해야 한다고 패키지 정보에 적혀 있습니다.",
    AdminUndeclared => "모든 사용자용 설치 파일인데 관리자 권한을 요청하는지 패키지 정보에 적혀 있지 않습니다. 일반 권한으로 실행하면 이전 버전만 지워지고 새 버전이 설치되지 않을 수 있어 실행하지 않습니다.",
    AdminUnreadDriver => "패키지 정보를 읽지 못해 이 드라이버를 설치할 때 관리자 권한이 필요한지 알 수 없습니다. 일반 권한으로 실행하면 이전 드라이버만 지워질 수 있어 실행하지 않습니다.",
    ServiceNeedsAdmin => "이 프로그램의 서비스가 실행 중입니다({services}). 업데이트하는 동안 멈췄다가 다시 켜려면 관리자 권한이 필요합니다.",
    ResultRebootToFinishCode => "업데이트를 마쳤지만 적용하려면 PC를 다시 시작해야 합니다 (0x{code}).",
    ResultInstallerTypeMismatch => "현재 설치된 방식과 새 패키지의 설치 형식이 달라 winget으로 자동 업데이트할 수 없습니다 (0x8A15008E).",
    ResultAdminRefused => "관리자 권한으로 실행 중이어서 winget이 이 프로그램의 업데이트를 거부했습니다 (0x{code}).",
    ResultInstallInProgress => "다른 설치 작업이 이미 진행 중입니다 (0x8A150102).",
    ResultInUse => "프로그램 또는 파일이 사용 중이어서 업데이트하지 못했습니다 (0x{code}).",
    ResultRebootBeforeInstall => "이전 작업 때문에 PC를 다시 시작해야 설치를 시작할 수 있습니다 (종료 코드 0x8A15010A).",
    ResultCancelledPermission => "업데이트 또는 권한 요청이 취소되었습니다.",
    ResultPromptCancelled => "Windows의 실행 확인에서 취소해 설치하지 않았습니다.",
    ResultElevationDeclined => "관리자 권한 요청이나 Windows의 실행 확인을 거절해 설치하지 않았습니다.",
    ResultElevationMissing => "관리자 권한이 없어 설치하지 못했습니다 (종료 코드 {exit_code}).",
    ResultRootUnavailable => "관리자 권한을 얻지 못해 실행하지 않았습니다. {detail}",
    ResultAptLocked => "다른 프로그램이 apt를 사용하고 있어 60초를 기다린 뒤 멈췄습니다. 바뀐 것은 없습니다.",
    ResultDpkgInterrupted => "이전에 중단된 apt 작업이 남아 있어 업데이트하지 못했습니다.",
    ResultSnapRunning => "프로그램이 실행 중이라 snap이 업데이트를 미뤘습니다.",
    ResultSystemFailed => "{manager} 명령이 실패했습니다 (종료 코드 {exit_code}). {detail}",
    ResultSystemGone => "{manager} 명령을 실행한 뒤 프로그램이 목록에서 없어졌습니다. {detail}",
    ResultSystemUnfinished => "{manager} 명령이 이 패키지의 설치를 마무리하지 못했습니다. {detail}",
    SystemAlsoRemoved => "{summary} 함께 지워진 패키지: {names}",
    ResultSystemUnchanged => "{manager} 명령은 끝났지만 새 버전으로 바뀌지 않았습니다.",
    ResultSystemReboot => "새 버전을 설치했습니다. PC를 다시 시작해야 새 버전이 쓰입니다.",
    ResultSystemChanges => "고르지 않은 패키지도 함께 바뀝니다. {packages}",
    ResultDebUnreadable => "받은 파일을 .deb 패키지로 읽을 수 없습니다.",
    ResultDebOtherPackage => "받은 파일은 다른 패키지입니다 (받은 파일: {found}, 설치된 패키지: {installed}).",
    ResultDebOtherArch => "받은 파일은 다른 CPU용 패키지입니다 (받은 파일: {found}, 설치된 패키지: {installed}).",
    ResultDebNotNewer => "받은 패키지의 버전이 설치된 버전보다 높지 않습니다 (받은 파일: {found}, 설치된 버전: {installed}).",
    ResultDebChanged => "확인을 마친 뒤 받은 파일이 바뀌어 설치하지 않았습니다.",
    SystemRemoved => "지워짐: {names}",
    SystemRemovesEssential => "배포판이 동작하는 데 필요한 패키지가 지워지므로 실행하지 않습니다.",
    SystemRemovesChosen => "업데이트하려고 고른 패키지가 지워지므로 실행하지 않습니다 (지워지는 패키지: {names}).",
    SystemSimulationFailed => "apt의 모의 실행에서 업데이트할 수 없는 것으로 나왔습니다. {detail}",
    SystemLaunchFailed => "{command} 명령을 실행하지 못했습니다: {detail}",
    SystemListFailed => "{manager} 목록을 읽지 못했습니다.",
    AptIndexOld => "apt 패키지 목록을 {date}에 마지막으로 받았습니다. 그 뒤에 나온 새 버전은 표시되지 않을 수 있습니다.",
    SystemNameInvalid => "이름이나 버전의 형식이 맞지 않아 명령에 넣지 않았습니다: {name}",
    AptMissing => "이 PC에는 apt가 없습니다.",
    ResultWingetIdMissing => "정확한 winget 패키지 ID가 없습니다.",
    ResultServiceProcessRunning => "프로그램의 서비스가 실행 중입니다: {processes} (서비스: {service}). 창을 닫아도 끝나지 않습니다.",
    ResultProcessReopened => "닫은 뒤 {parent} 프로그램이 다시 실행했습니다: {processes}",
    ResultInstalledSeparately => "새 버전이 별도 항목으로 설치되었습니다: {name} (버전 {version})",
    ResultDownloadCancelled => "다운로드 중에 취소했습니다. 설치는 시작되지 않았습니다.",
    ResultAntivirusBlocked => "백신이 설치 파일을 막았습니다 (코드 {code}).",
    ResultAppRunning => "프로그램이 실행 중입니다: {processes}",
    ResultUnverified => "SHA-256 검증 정보가 없어 자동 실행을 차단했습니다.",
    ResultAssetAmbiguous => "설치할 배포 파일 후보가 여러 개이거나 하나로 정하기 어려워 직접 선택해야 합니다.",
    ResultRecentRelease => "최소 경과일 미만(최근 출시) 릴리스입니다.",
    ResultOwnerChanged => "저장소 소유자가 변경된 프로그램입니다.",
    ResultProtected => "덮어쓰기 방지가 설정된 프로그램입니다.",
    ResultPlanDrifted => "업데이트 계획을 만든 뒤 버전·배포 파일·해시 정보가 바뀌어 실행하지 않았습니다.",
    ResultCancelledBeforeRun => "실행하기 전에 작업이 취소되었습니다.",
    ResultAppMissing => "프로그램 목록에서 해당 프로그램을 찾지 못했습니다.",
    ResultConfigKept => "{summary} 기존 설정 파일 {count}개를 유지했습니다.",
    ResultEarlierWingetUnverified => "이전에 확인한 결과로 만든 계획이라 실행하기 전에 winget에서 다시 확인해야 하지만, 확인하지 못해 실행하지 않았습니다: {detail}",
    WingetRunFailed => "winget을 실행하지 못했습니다: {detail}",
    InstallerLaunchFailed => "설치 파일을 실행하지 못했습니다: {detail}",
    InstallerTaskFailed => "설치 작업을 실행하지 못했습니다: {detail}",
    TempFolderFailed => "임시 폴더를 만들지 못했습니다: {detail}",
    FilePrepareFailed => "파일을 준비하지 못했습니다: {detail}",
    InstallerExitCodeFailed => "설치 종료 코드를 확인하지 못했습니다 (오류 코드 {code}).",
    InstallerWaitFailed => "설치 완료를 기다리는 중 오류가 발생했습니다 (코드 {code}).",
    InstallerHandleMissing => "설치 프로그램 정보를 받아오지 못해 종료 코드를 확인할 수 없습니다.",
    InstallerLaunchFailedCode => "설치 파일을 실행하지 못했습니다 (Windows 오류 코드 {code}).",
    ComInitFailed => "Windows 시스템 구성 요소(COM) 초기화에 실패했습니다 (HRESULT 0x{code}).",
    InstallerWindowsOnly => "설치 파일 실행은 Windows에서만 지원합니다.",
    // 다음 조치
    NextCheckPermission => "프로그램을 닫고 권한을 확인한 뒤 다시 시도하세요.",
    NextRetryInstall => "설치 창에서 취소했다면 다시 시도하고, 실패했다면 프로그램이 닫혀 있는지와 권한을 확인하세요.",
    NextCheckFolderRollback => "설치 폴더의 실행 파일 상태를 확인하고 필요하면 되돌리기를 실행하세요.",
    NextCheckVersionManually => "업데이트 확인을 다시 실행하거나 프로그램을 열어 버전을 직접 확인하세요.",
    NextCheckAdminApproval => "관리자 권한 승인 여부와 설치 파일 상태를 확인하세요.",
    NextRestoreManually => "백업 폴더({backup_path}\\payload)의 파일을 대상 위치({target_path})로 직접 복사해 복원하세요.",
    NextCheckClosed => "프로그램이 닫혀 있는지 확인하고 다시 시도하세요.",
    NextCheckAssetLayout => "배포 파일 구성과 기존 실행 파일 이름을 확인하세요.",
    NextCheckDisk => "디스크 여유 공간과 권한을 확인하세요.",
    NextCheckExeLocation => "프로그램 폴더의 실행 파일 위치를 확인한 뒤 업데이트 확인을 실행하세요.",
    NextArchiveRejected => "보안 기준을 통과하지 못한 압축 파일이므로 릴리스 페이지를 확인하세요.",
    NextCheckLocation => "프로그램 위치를 확인한 뒤 업데이트 확인을 다시 실행하세요.",
    NextCheckSource => "배포 출처와 릴리스 공지를 직접 확인하세요.",
    NextMaybeTampered => "손상되었거나 변조된 파일일 수 있으므로 배포 페이지를 확인하세요.",
    NextCheckNetwork => "네트워크 상태를 확인한 뒤 다시 시도하세요.",
    NextCheckPermissionNetwork => "프로그램을 닫고 권한과 네트워크 상태를 확인한 뒤 다시 시도하세요.",
    NextRestartPc => "작업을 저장한 뒤 PC를 다시 시작하세요.",
    NextRestartProgram => "실행 중인 프로그램을 닫았다가 다시 열면 새 버전이 쓰입니다.",
    NextRootUnavailable => "sudo를 쓸 수 있는 계정으로 터미널에서 {app} CLI를 실행하세요.",
    NextWaitApt => "다른 설치나 자동 업데이트가 끝난 뒤 다시 시도하세요.",
    NextDpkgConfigure => "터미널에서 sudo dpkg --configure -a를 실행한 뒤 다시 시도하세요.",
    NextSystemRetry => "{manager} 오류를 확인한 뒤 다시 시도하세요.",
    NextUpdateInTerminal => "터미널에서 apt로 직접 확인하세요.",
    NextAllowSystemChanges => "함께 바뀌는 패키지를 확인한 뒤 별도 확인 옵션(--allow-system-changes)을 지정하세요.",
    NextUpdateManually => "기존 설치 방식을 확인한 뒤 릴리스 페이지나 공식 설치 파일로 직접 업데이트하세요.",
    NextReopenNormal => "앱을 닫고 일반 권한으로 다시 연 뒤 업데이트를 실행하세요.",
    NextWaitInstall => "진행 중인 설치가 끝난 뒤 다시 시도하세요.",
    NextCloseAllAndRetry => "실행 중인 프로그램과 관련 창을 모두 닫은 뒤 다시 시도하세요.",
    NextRebootAndRetry => "작업을 저장하고 PC를 다시 시작한 뒤 업데이트를 다시 실행하세요.",
    NextRestartThenReinstall => "작업을 저장하고 PC를 다시 시작한 뒤, 공식 설치 파일로 이 프로그램을 다시 설치하세요.",
    NextRestartAdvised => "새 드라이버가 적용되었는지 확인할 수 없어, 작업을 저장한 뒤 PC를 다시 시작하는 것을 권합니다.",
    NextCheckWinget => "winget 설치 상태를 확인하세요.",
    NextRetryOrInstallYourself => "프로그램과 관련 창을 모두 닫은 뒤 다시 시도하세요. 다시 실패하면 공식 설치 파일을 받아 직접 설치하세요.",
    NextUseOwnUpdater => "프로그램 안의 업데이트 기능이나 공식 설치 파일로 직접 업데이트하세요.",
    NextWaitForCatalog => "winget 패키지 정보가 아직 갱신되지 않았을 수 있습니다. 하루쯤 뒤에 다시 시도하세요.",
    NextRunAsAdminOrOwnUpdater => "앱을 관리자 권한으로 다시 실행해 시도하거나, 프로그램 안의 업데이트 기능을 사용하세요.",
    NextContinueAsAdmin => "이 항목만 관리자 권한으로 이어서 실행하거나, 프로그램 안의 업데이트 기능을 사용하세요.",
    NextAskPcAdmin => "이 PC의 관리자에게 winget 사용 허용을 문의하세요.",
    NextRemovePin => "버전을 고정한 이유를 확인한 뒤, 업데이트하려면 터미널에서 winget pin remove로 고정을 해제하세요.",
    NextTryLater => "잠시 뒤 다시 시도하세요.",
    NextCheckRequirements => "공식 사이트에서 필요한 Windows 버전과 구성 요소를 확인하세요.",
    NextUnknownCode => "공식 자료에서 뜻을 확인하지 못한 코드입니다. 이 코드로 원인을 검색하거나 공식 설치 파일로 직접 업데이트하세요.",
    NextAllowUninstallPrevious => "실패하면 프로그램이 없어질 수 있습니다. 따로 만든 환경과 설정을 백업한 뒤 별도 확인 옵션(--allow-uninstall-previous)을 지정하세요.",
    NextAllowDriverUpdate => "다시 설치할 드라이버 파일을 준비한 뒤 별도 확인 옵션(--allow-driver-update)을 지정하세요.",
    NextAllowLocaleChange => "언어가 바뀌어도 괜찮으면 별도 확인 옵션(--allow-locale-change)을 지정하세요.",
    NextAllowOverwriteModified => "바뀐 파일을 덮어쓰고 설치하려면 별도 확인 옵션(--overwrite-modified)을 지정하세요.",
    NextAllowStopServices => "그 서비스를 쓰는 작업을 마친 뒤 별도 확인 옵션(--stop-services)을 지정하세요. 업데이트가 실패해도 서비스는 다시 켭니다.",
    NextServiceNotStopped => "그 서비스를 쓰는 프로그램을 닫고 다시 시도하거나, 프로그램 안의 업데이트 기능을 사용하세요.",
    NextAllowScopeChange => "관리자 권한으로 실행 중이면 일반 권한으로 다시 여세요. 다른 파일을 선택하거나, 설치 범위가 달라져도 되면 별도 확인 옵션(--allow-scope-change)을 지정하세요.",
    NextApproveAdmin => "다시 실행하고 관리자 권한 확인 창에서 허용하세요.",
    NextCheckInterrupted => "프로그램이 열리는지 확인하고, 문제가 있으면 다시 업데이트하거나 기록에서 되돌리세요.",
    NextKeepOrReinstallScope => "지금 버전을 그대로 쓰거나, 삭제한 뒤 새 버전을 직접 설치하세요.",
    NextRemoveOtherScope => "쓰지 않는 쪽을 삭제한 뒤 업데이트를 다시 확인하세요.",
    NextReinstallCommand => "아래 명령을 터미널에서 실행하거나 공식 설치 파일로 다시 설치하세요.",
    NextReinstallCommandLeftover => "남은 폴더({path})에 직접 만든 파일이 있으면 먼저 다른 곳에 복사하세요. 그런 다음 아래 명령을 터미널에서 실행하거나 공식 설치 파일로 다시 설치하세요.",
    NextReinstallFromRelease => "릴리스 페이지에서 설치 파일을 받아 다시 설치하세요.",
    NextFinishThenRefresh => "실행 중인 설치 창을 마친 뒤 업데이트 확인을 다시 실행해 설치 상태를 확인하세요.",
    NextSkipThisVersion => "프로그램이 정상으로 열리는지 확인하고, 문제가 없으면 이 버전을 건너뛰세요.",
    NextRefreshList => "업데이트 확인을 다시 실행하세요.",
    NextCloseParent => "{parent} 프로그램을 먼저 닫은 뒤 다시 시도하세요.",
    NextStopService => "프로그램 안에서 업데이트하거나, 서비스를 멈춘 뒤 다시 시도하세요: {service}",
    NextRemoveOldVersion => "이전 버전이 남아 있습니다. 쓰지 않으면 삭제하세요: {name}",
    NextCheckAntivirus => "백신 기록에서 차단된 파일을 확인하세요. 신뢰할 수 있는 파일인지 확인한 뒤에만 허용하세요.",
    NextCloseApp => "강제 종료하지 않습니다. 프로그램을 직접 닫은 뒤 다시 확인하세요.",
    NextAllowUnverified => "릴리스 페이지를 확인한 뒤 별도 확인 옵션(--allow-unverified)을 지정하세요.",
    NextAllowVersionMismatch => "파일 내용을 확인한 뒤 별도 확인 옵션(--allow-version-mismatch)을 지정하세요.",
    NextSelectAsset => "확인 화면 또는 --asset 옵션으로 사용할 파일을 고르세요.",
    NextAllowRecent => "경과일을 확인한 뒤 별도 확인 옵션(--allow-recent)을 지정하세요.",
    NextAllowOwnerChange => "변경된 소유자를 확인한 뒤 별도 확인 옵션(--allow-owner-change)을 지정하세요.",
    NextAllowProtected => "덮어쓰기 방지를 해제하거나 --allow-protected 옵션으로 직접 허용한 뒤 진행하세요.",
    NextCheckNewAsset => "릴리스 페이지에 새 버전 파일이 올라왔는지 확인하세요.",
    NextInstallFromReleasePage => "릴리스 페이지에서 직접 받아 설치하세요.",
    NextInstallOwnRelease => "{app} 자체 업데이트를 실행하세요.",
    NextOpenReleasePage => "릴리스 페이지를 직접 열어 확인하세요.",
    NextReopenOrExclude => "앱을 닫고 일반 권한으로 다시 열거나, 이 항목을 제외하고 진행하세요.",
    #[serde(alias = "next_replan")]
    NextRecreatePlan => "업데이트 확인을 다시 실행한 뒤 업데이트 계획을 다시 만드세요.",
    NextWithWarning => "{action} ({warning})",
    // 다운로드 · 압축 검증
    ZipTotalTooLarge => "보안 차단: 압축을 풀었을 때 총 크기가 허용 한도를 초과했습니다.",
    InstallerZipEmpty => "ZIP 안에 설치 파일(.exe/.msi)이 없습니다.",
    InstallerZipSeveral => "ZIP 안에 실행할 수 있는 파일이 {count}개 있어 무엇을 실행할지 정할 수 없습니다: {files}",
    ZipSymlinkPath => "보안 차단: 심볼릭 링크 경로가 포함되어 차단했습니다.",
    ArchiveSpecialFile => "보안 차단: 압축 파일 안에 장치 파일이나 파이프가 있어 차단했습니다 ({path}).",
    ReplaceThroughLink => "프로그램 폴더 안의 폴더가 다른 위치를 가리키는 링크라서 교체하지 않았습니다 ({path}).",
    ZipEntryTooLarge => "보안 차단: 압축을 풀었을 때 파일 크기가 비정상적으로 커서 차단했습니다.",
    ZipPathInvalid => "보안 차단: 압축 파일 안에 올바르지 않은 경로가 있습니다 ({path}).",
    ZipSymlink => "보안 차단: 압축 파일 안에 심볼릭 링크가 포함되어 차단했습니다 ({path}).",
    ZipPathEscape => "보안 차단: 압축 파일이 지정된 폴더 바깥으로 풀리려 해 차단했습니다 ({path}).",
    ZipNameUnreadable => "압축 파일 안의 파일 이름을 읽지 못했습니다: {detail}",
    ZipEntryUnreadable => "압축 파일 안의 항목을 읽지 못했습니다: {detail}",
    ZipTooManyFiles => "압축 파일 안의 파일 수가 허용 한도({max}개)를 초과했습니다.",
    ZipOpenFailed => "ZIP 파일을 열지 못했습니다: {detail}",
    HashMismatchDeleted => "해시(SHA-256)가 일치하지 않아 내려받은 파일을 삭제했습니다 (예상값 {expected}, 실제값 {actual}).",
    DownloadInterrupted => "다운로드가 중단되었습니다: {detail}",
    DownloadStalled => "{seconds}초 동안 받은 데이터가 없어 다운로드를 멈췄습니다.",
    DownloadServerBusy => "다운로드 서버가 {seconds}초 뒤에 다시 시도하도록 요청했습니다 (HTTP {status}).",
    DownloadRetriesFailed => "{count}회 다시 시도했지만 다운로드하지 못했습니다. {reason}",
    DownloadWriteFailed => "받은 파일을 저장하지 못했습니다: {detail}",
    DownloadRedirectLimit => "다운로드 중 주소 이동(리다이렉트) 횟수를 초과했습니다.",
    DownloadHttpError => "다운로드 서버에서 오류가 발생했습니다 (HTTP {status}).",
    DownloadEmpty => "서버가 빈 파일을 보냈습니다.",
    DownloadRedirectInvalid => "이동할 주소(리다이렉트)가 올바르지 않습니다: {detail}",
    DownloadConnectFailed => "다운로드 서버에 연결하지 못했습니다: {detail}",
    DownloadCancelled => "다운로드가 취소되었습니다.",
    DownloadClientFailed => "다운로드 준비에 실패했습니다: {detail}",
    DownloadHttpsOnly => "보안상 https:// 다운로드 주소만 허용합니다.",
    DownloadUrlInvalid => "올바르지 않은 다운로드 주소입니다: {detail}",
    // 백업 · 파일 교체
    BackupRelativePathFailed => "파일의 상대 경로를 계산하지 못했습니다: {detail}",
    BackupPathEmpty => "백업 경로가 비어 있습니다: {path}",
    BackupPathUnsafe => "안전하지 않은 백업 경로입니다: {path}",
    BackupPathAbsolute => "절대 경로가 백업 목록에 포함되어 있습니다: {path}",
    BackupPathInvalid => "올바르지 않은 백업 경로입니다: {path}",
    BackupDeleteOutsideRoot => "백업 폴더 바깥의 경로를 삭제하려는 시도를 차단했습니다: {path}",
    RestoreVerifyFileFailed => "복원한 파일의 크기·해시(SHA-256) 검증에 실패했습니다 ({path}).",
    BackupSourceFileMissing => "백업 원본 파일이 없습니다: {path}",
    AddedFileDeleteFailed => "새로 추가된 파일이 삭제되었는지 확인하지 못했습니다 ({path}).",
    BackupListMissing => "백업에 교체된 파일 목록이 없어 복원할 수 없습니다.",
    RestoreVerifyFailed => "복원한 파일의 크기·해시(SHA-256)가 백업 원본과 일치하지 않습니다.",
    BackupSourceMissing => "백업 원본 파일을 찾지 못했습니다.",
    TargetFileNameUnknown => "대상 파일 이름을 확인할 수 없습니다.",
    FileCopyFailed => "파일을 복사하지 못했습니다 ({path}): {detail}",
    ReplaceFileError => "파일을 교체하는 중 오류가 발생했습니다 ({path}).",
    FolderCreateFailed => "폴더를 만들지 못했습니다 ({path}): {detail}",
    NewConfigCopyFailed => "새 기본 설정 파일을 복사하지 못했습니다: {detail}",
    NewConfigKeepFailed => "새 기본 설정 파일을 보관하지 못했습니다: {detail}",
    ReplaceListReadFailed => "교체할 파일 목록을 확인하지 못했습니다: {detail}",
    ReplaceListSaveFailed => "교체한 파일 목록을 저장하지 못했습니다: {detail}",
    TargetExeNameUnknown => "대상 실행 파일 이름을 확인할 수 없습니다.",
    ReplaceExeAmbiguous => "새 배포 파일에 같은 이름의 실행 파일({file})이 {count}개 있어 어느 파일로 교체할지 정할 수 없습니다.",
    ReplaceDiskSpaceLow => "{drive}의 여유 공간이 부족합니다 (필요 약 {required_mb} MB, 남은 공간 {free_mb} MB)",
    ReplaceExeNotFound => "새 배포 파일에서 기존 실행 파일({file})과 일치하는 파일을 찾지 못했습니다.",
    ReplaceExeNameUnknown => "기존 실행 파일 이름을 알 수 없어 교체할 수 없습니다.",
    BackupFileNameUnknown => "백업 파일 이름을 확인할 수 없습니다.",
    BackupDiskSpaceLow => "백업에 필요한 디스크 여유 공간이 부족합니다 (필요 약 {required_mb} MB, 남은 공간 {free_mb} MB).",
    BackupTargetMissing => "백업할 대상 경로가 없습니다: {path}",
    ReplaceRolledBack => "파일 교체에 실패해 원래 상태로 복원했습니다: {cause}",
    ReplaceRestoreFailedPaths => "파일 교체에 실패했고 자동 복원도 실패했습니다: {cause} / 복원 오류: {restore_error} / 백업 위치: {backup_path} / 대상 위치: {target_path}",
    InjectedFailure => "테스트용으로 발생시킨 실패입니다 ({path}).",
    // CLI
    CliInventoryRequired => "저장된 프로그램 목록이 없습니다. 먼저 scan 또는 check를 실행하세요.",
    CliSkipVersionRequired => "건너뛸 버전을 지정하세요 (현재 확인된 최신 버전이 없습니다).",
    CliAssetFormat => "여러 프로그램을 선택할 때는 --asset 형식이 <id>=<파일명>이어야 합니다: {spec}",
    CliPlanMismatch => "지정한 프로그램 ID가 계획({plan_id})의 대상 목록과 일치하지 않습니다.",
    CliSuggestPrivacy => "검색할 프로그램 이름이 GitHub 검색 API로 전송됩니다. 자동으로 연결하지 않으며, 직접 검토한 뒤 연결해야 합니다.",
    // 데스크톱
    DesktopInventoryMissing => "프로그램 목록을 불러오지 못했습니다.",
    DesktopInventoryUpdateFailed => "프로그램 목록을 갱신하지 못했습니다.",
    DesktopRepoFormat => "저장소 형식은 owner/repo 또는 https://github.com/owner/repo여야 합니다.",
    DesktopUrlInvalid => "올바르지 않은 주소입니다.",
    DesktopHttpsOnly => "보안상 https:// 주소만 열 수 있습니다.",
    DesktopBrowserFailed => "기본 브라우저로 주소를 열지 못했습니다.",
    DesktopFolderFailed => "폴더를 열지 못했습니다.",
    DesktopWindowsOnly => "Windows에서만 지원하는 기능입니다.",
    DesktopSearchStateLocked => "검색 상태 잠금에 실패했습니다.",
    DesktopIconFailed => "아이콘을 불러오지 못했습니다: {detail}",
    FailureNeedsComponent => "이 설치 파일에는 {component} 설치가 먼저 필요합니다.",
    FailureInstallerStated => "설치 파일이 알린 이유: {detail}",
    FailureInstallerDiskFull => "디스크 공간이 부족해 설치하지 못했습니다.",
    FailureInstallerAccessDenied => "파일이나 설정을 바꿀 권한이 없어 설치하지 못했습니다.",
    FailureInstallerBusy => "다른 설치 작업이 진행 중이라 설치하지 못했습니다.",
    FailureInstallerOtherVersion => "다른 버전이 이미 설치되어 있어 설치하지 못했습니다.",
    FailureInstallerPolicy => "이 PC의 정책이 설치를 막았습니다.",
    FailureInstallerUnsupported => "설치 파일이 이 PC의 Windows 버전이나 프로세서를 지원하지 않습니다.",
    FailureInstallerDamaged => "설치 파일을 열 수 없거나 파일이 손상되었습니다.",
    NextInstallComponent => "공식 사이트에서 {component} 설치 후 다시 시도하세요.",
    NextAskPcAdminInstall => "이 PC의 관리자에게 설치를 허용해 달라고 문의하세요.",
    NextFreeSpaceRetry => "디스크 공간을 확보한 뒤 다시 시도하세요.",
    NextFollowInstaller => "설치 파일이 알린 조건을 갖춘 뒤 다시 시도하세요.",
    CautionArchived => "보관 처리된 저장소라 앞으로 업데이트가 없을 수 있습니다.",
    CautionDisabled => "GitHub가 사용을 중지한 저장소입니다.",
    CautionFork => "다른 저장소를 복제해 만든 프로젝트입니다. 찾는 저장소가 맞는지 확인하세요.",
    CautionStale => "마지막으로 코드가 바뀐 지 {years}년이 넘었습니다.",
    CautionMoved => "저장소가 {to} 위치로 옮겨졌습니다. 소유자가 바뀌었는지 확인하세요.",
    CautionPrereleaseOnly => "정식 릴리스가 없어 시험판을 표시합니다.",
    CautionNoRelease => "설치할 수 있는 릴리스가 없습니다.",
    CautionTagNotFound => "{tag} 릴리스를 찾지 못했습니다.",
    CautionTagSimilar => "{tag} 릴리스를 찾지 못했습니다. {similar} 릴리스는 있습니다.",
    CautionPrerelease => "시험판 릴리스입니다.",
    CautionRepoMismatch => "고른 저장소와 다릅니다. 지금은 다른 저장소가 이 이름을 씁니다.",
    CautionChoosePackage => "패키지마다 릴리스가 따로 있는 저장소입니다. 패키지를 고르세요: {packages}",
    CautionRecentRelease => "출시한 지 {age}일 된 릴리스입니다. 문제가 알려지기 전일 수 있습니다.",
    CautionNoAsset => "이 PC에서 설치할 수 있는 배포 파일이 없습니다.",
    CautionChooseAsset => "배포 파일을 하나로 정하지 못했습니다. 직접 고르세요.",
    CautionUnverified => "배포 파일을 대조할 SHA-256 값이 없습니다.",
    CautionMayElevate => "설치할 때 관리자 권한을 요청할 수 있습니다.",
    CautionElevates => "설치하려면 관리자 권한이 필요합니다.",
    CautionAlreadyInstalled => "이미 설치되어 있습니다: {name} (버전 {version})",
    CautionSameRepo => "같은 저장소의 프로그램이 설치되어 있습니다: {name}. 같은 프로그램인지 확인하세요.",
    CautionSameName => "이름이 같은 프로그램이 설치되어 있습니다: {name}. 같은 프로그램인지 확인하세요.",
    CautionOwnRepo => "{app} 자신의 저장소입니다. 자체 업데이트로 업데이트하세요.",
    RepoInputInvalid => "저장소는 owner/repo 또는 https://github.com/owner/repo 형식으로 입력하세요.",
    StepReviewFindings => "확인한 내용을 사용자에게 보여 주고 설치해도 되는지 물어보세요.",
    StepMakePlan => "동의를 받으면 설치 계획을 만드세요.",
    StepChooseAsset => "배포 파일 목록에서 하나를 골라 다시 실행하세요.",
    StepUseSimilarTag => "{tag} 릴리스 확인",
    StepShowPlan => "계획과 필요한 확인 항목을 사용자에게 보여 주고 승인을 받으세요.",
    StepRunPlan => "승인을 받은 뒤 계획을 실행하세요.",
    StepReadSetup => "저장소의 README에서 처음 설정하는 방법을 확인하세요: {url}",
    StepProposeSetup => "설정할 내용을 사용자에게 제안하고, 승인받은 것만 적용하세요.",
    StepRecordSetup => "적용한 설정을 기록하세요. 비밀번호와 키는 적지 마세요.",
    StepUpdateInstead => "이미 설치되어 있으므로 새로 설치하지 말고 업데이트하세요.",
    InstallAlreadyInstalled => "이미 설치되어 있습니다: {name}",
    InstallAssetReplaced => "계획을 만든 뒤 배포 파일이 지워지거나 바뀌었습니다: {file}",
    InstallOwnApp => "{app} 자신은 이 방법으로 설치하지 않습니다.",
    InstallNoFile => "이 PC에 설치할 수 있는 배포 파일이 없습니다.",
    InstallChooseFile => "설치할 배포 파일을 골라야 합니다.",
    InstallChoosePackage => "설치할 패키지를 골라야 합니다: {packages}",
    InstallFolderInUse => "설치할 폴더가 비어 있지 않습니다: {path}",
    InstallFolderNotAllowed => "이 폴더에는 설치할 수 없습니다: {path}",
    InstallNeedsConsent => "계속하려면 확인이 필요합니다.",
    ConfirmRecent => "출시한 지 {age}일 된 릴리스 사용",
    ConfirmUnverified => "SHA-256으로 검증할 수 없는 파일 설치",
    ConfirmUnsigned => "서명이 없는 파일 설치",
    ConfirmElevated => "관리자 권한으로 설치",
    ConfirmSystemChanges => "다른 패키지도 함께 변경: {packages}",
    InstallDone => "설치하고 목록에 등록했습니다: {name} {version}",
    InstallEntryUnclear => "설치 파일은 끝났지만 새로 등록된 항목이 이 프로그램인지 확인하지 못했습니다: {names}",
    InstallEntryNotFound => "설치 파일은 끝났지만 새로 등록된 프로그램을 찾지 못했습니다.",
    InstallNotRegistered => "설치했지만 목록에 등록하지 못했습니다: {detail}",
    InstallFileIsInstaller => "바로 실행하는 프로그램이 아니라 설치 파일입니다.",
    InstallSignatureBroken => "파일의 서명이 올바르지 않습니다.",
    InstallSizeDiffers => "받은 파일의 크기가 릴리스에 적힌 크기와 다릅니다.",
    InstallNoProgram => "받은 파일에서 이 PC에서 실행할 프로그램을 찾지 못했습니다.",
    InstallMoveFailed => "파일을 설치 폴더로 옮기지 못했습니다: {detail}",
    InstallDiskLow => "{drive} 여유 공간이 부족합니다 (필요 {required_mb} MB, 여유 {free_mb} MB).",
    InterruptedInstall => "설치 도중에 {app} 앱이 꺼져 설치되었는지 확인하지 못했습니다.",
    ProgressInstallPlace => "파일을 설치 폴더로 옮기는 중...",
    ProgressInstallRegister => "설치된 프로그램을 확인하고 등록하는 중...",
    NextLinkInstalled => "업데이트 확인을 다시 실행하고, 이 프로그램이 맞으면 저장소를 연결하세요.",
    NextCheckInstalledYourself => "프로그램이 설치되었는지 확인하고 업데이트 확인을 다시 실행하세요.",
    NextChooseEmptyFolder => "비어 있거나 아직 없는 폴더를 고르세요. 예: {path}",
    NextConfirmOptions => "사용자에게 알리고 승인받은 항목의 옵션을 붙여 다시 실행하세요.",
    NextInspectAgain => "저장소를 다시 확인하고 계획을 새로 만드세요.",
    SetupTextEmpty => "기록할 내용을 입력하세요.",
    SetupTextTooLong => "기록은 {max}자까지 쓸 수 있습니다 (현재 {count}자).",
    SetupLooksSecret => "비밀번호나 키로 보이는 값이 있어 기록하지 않았습니다. 값을 빼고 다시 기록하세요.",
    SetupStepNotFound => "설정 기록을 찾지 못했습니다: {step}",
    SetupSourceInvalid => "참고 링크는 https 주소로 입력하세요.",
    InstallVersionDiffers => "프로그램이 등록한 버전({installed})이 릴리스 버전({planned})과 다릅니다.",
    ConfirmUntrusted => "이 PC가 신뢰하지 않는 서명의 파일 설치",
    CliInstallPlanMismatch => "설치 계획({plan_id})은 다른 저장소({repo})의 계획입니다.",
    SelfUpToDate => "{app} 최신 버전을 쓰고 있습니다.",
    SelfUnknownInstall => "{app} 설치 형태를 알 수 없어 자체 업데이트를 실행할 수 없습니다.",
    SelfDevelopmentBuild => "개발용 빌드라 자체 업데이트를 실행할 수 없습니다.",
    SelfAssetMissing => "새 릴리스에 이 설치 형태의 배포 파일이 없습니다.",
    SelfPackageOrder => "apt가 설치된 버전({installed})을 {latest}보다 높게 보아 자동으로 업데이트할 수 없습니다.",
    SelfChecksumMissing => "새 릴리스에서 배포 파일의 SHA-256을 찾지 못해 업데이트하지 않습니다.",
    SelfChecksumConflict => "릴리스에 적힌 SHA-256과 GitHub가 계산한 값이 달라 업데이트하지 않습니다.",
    SelfChangedSincePlan => "계획을 만든 뒤 {app}의 버전이나 위치가 바뀌었습니다.",
    SelfAppRunning => "다른 {app} 창이나 명령이 실행 중이라 시작하지 않았습니다.",
    SelfWrongFile => "받은 파일이 {app}의 새 버전이 아니어서 바꾸지 않았습니다.",
    SelfFolderNotWritable => "{app} 폴더에 쓸 권한이 없어 바꾸지 않았습니다.",
    SelfReplaceFailed => "파일을 바꾸지 못해 이전 버전으로 되돌렸습니다: {detail}",
    SelfCancelled => "바꾸기 전에 취소했습니다.",
    SelfReplacing => "새 버전의 파일로 바꾸는 중... (취소 불가)",
    SelfUpdated => "{app} {version} 버전으로 업데이트했습니다.",
    SelfReadyToInstall => "새 버전을 받아 검증했습니다.",
    SelfUndone => "지난번 업데이트가 도중에 멈춰 이전 버전의 {app} 파일로 되돌렸습니다.",
    SelfRestoreFailed => "이전 파일로 되돌리지 못했습니다 ({path} 폴더에 남아 있습니다): {detail}",
    SelfRecoveryUnclear => "{path} 폴더에 알 수 없는 업데이트 파일이 있어 아무것도 바꾸지 않았습니다.",
    SelfNotUpdated => "{version} 버전으로 업데이트되지 않았습니다. 지금 버전을 계속 쓸 수 있습니다.",
    SelfSetupChanged => "받아 둔 설치 파일이 없어졌거나 바뀌어 실행하지 않았습니다.",
    SelfSetupNotStarted => "설치 파일을 시작하지 못했습니다.",
    NextSelfDowngradeDeb => "릴리스 페이지에서 {file} 파일을 받은 뒤 터미널에서 실행하세요: {command}",
    NextSelfCheckAgain => "업데이트를 다시 확인하세요.",
    NextSelfCloseApp => "다른 {app} 창과 실행 중인 명령을 끝낸 뒤 다시 시도하세요.",
    NextSelfFolder => "{app} 폴더를 쓸 수 있는 위치로 옮기거나, 릴리스 페이지에서 직접 받으세요.",
    NextSelfRecovery => "그 폴더를 다른 곳으로 옮긴 뒤 다시 시도하세요.",
    NextSelfRestart => "{app} 앱을 다시 시작하면 새 버전이 적용됩니다.",
    NextSelfInstallerRuns => "{app} 종료 후 설치가 시작됩니다.",
    BackgroundRegisterFailed => "정기 확인 예약 작업을 바꾸지 못했습니다: {detail}",
    BackgroundQueryFailed => "예약 작업을 확인하지 못했습니다: {detail}",
    BackgroundSettingsUnreadable => "설정 파일을 읽지 못해 그대로 두었습니다: {detail}",
    // 위의 `detail`에 들어가는 단계별 이유
    BackgroundStepFile => "예약 파일 처리 실패 ({detail})",
    BackgroundStepAccount => "현재 계정 확인 실패",
    BackgroundStepStart => "{command} 시작 실패 ({detail})",
    BackgroundStepExit => "{command} 종료 코드 {code} ({detail})",
    BackgroundStepExitOnly => "{command} 종료 코드 {code}",
    BackgroundStepNotMade => "등록한 예약을 찾을 수 없음",
    BackgroundStepStillThere => "예약이 남아 있음",
    BackgroundUnsupported => "설치하거나 압축을 풀어 쓰는 {app}에서만 켤 수 있습니다.",
    BackgroundInterval => "간격은 {min}시간에서 {max}시간 사이로 정하세요.",
    BackgroundIsolated => "자료 폴더를 따로 지정해 실행하는 동안에는 예약 작업을 바꾸지 않습니다.",
}

impl MessageCode {
    /// JSON과 언어 파일에서 쓰는 코드 문자열.
    pub fn as_str(self) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::String(code)) => code,
            _ => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Param {
    Number(i64),
    Message(Box<Message>),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub code: MessageCode,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Param>,
}

impl Message {
    pub fn new(code: MessageCode) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
        }
    }

    pub fn with(mut self, name: &str, value: impl Into<Param>) -> Self {
        self.params.insert(name.to_string(), value.into());
        self
    }

    /// 번역하지 않는 외부 원문(운영체제 · 네트워크 오류, winget 출력, 식별자).
    pub fn external(text: impl fmt::Display) -> Self {
        Self::new(MessageCode::External).with("detail", text.to_string())
    }

    /// 자신이나 값으로 들어 있는 문장 가운데 이 코드를 찾는다.
    pub fn find(&self, code: MessageCode) -> Option<&Message> {
        if self.code == code {
            return Some(self);
        }
        self.params.values().find_map(|p| match p {
            Param::Message(inner) => inner.find(code),
            _ => None,
        })
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.params.get(name)? {
            Param::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// 기존 JSON 문장 필드에 넣는 한국어 문장.
impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&fill(self.code.compat_template(), |name| {
            match self.params.get(name) {
                Some(Param::Number(n)) => Some(n.to_string()),
                Some(Param::Message(m)) => Some(m.to_string()),
                Some(Param::Text(t)) => Some(t.clone()),
                None => (name == "app").then(|| crate::product::NAME.to_string()),
            }
        }))
    }
}

impl std::error::Error for Message {}

macro_rules! param_from {
    (number: $($n:ty),+; text: $($t:ty),+ $(,)?) => {
        $(impl From<$n> for Param {
            fn from(v: $n) -> Self {
                Param::Number(i64::try_from(v).unwrap_or(i64::MAX))
            }
        })+
        $(impl From<$t> for Param {
            fn from(v: $t) -> Self {
                Param::Text(v.to_string())
            }
        })+
    };
}

param_from! {
    number: i64, i32, u32, u16, u64, usize;
    text: String, &String, &str, serde_json::Error,
        reqwest::Error, reqwest::StatusCode, url::ParseError, tokio::task::JoinError,
        zip::result::ZipError, std::path::StripPrefixError, std::path::Display<'_>,
}

impl From<Message> for Param {
    fn from(v: Message) -> Self {
        Param::Message(Box::new(v))
    }
}

impl From<&Message> for Param {
    fn from(v: &Message) -> Self {
        v.clone().into()
    }
}

/// 입출력 오류로 감싼 [`Message`]는 코드와 값을 유지한다.
impl From<&std::io::Error> for Param {
    fn from(v: &std::io::Error) -> Self {
        match v.get_ref().and_then(|e| e.downcast_ref::<Message>()) {
            Some(m) => m.into(),
            None => Param::Text(v.to_string()),
        }
    }
}

impl From<std::io::Error> for Param {
    fn from(v: std::io::Error) -> Self {
        (&v).into()
    }
}

impl From<crate::PatchCrabError> for Param {
    fn from(v: crate::PatchCrabError) -> Self {
        v.message().into()
    }
}

/// `msg!(Code, name = value)`로 [`Message`]를 만든다.
#[macro_export]
macro_rules! msg {
    ($code:ident $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::message::Message::new($crate::message::MessageCode::$code)
            $(.with(stringify!($name), $value))*
    };
}
