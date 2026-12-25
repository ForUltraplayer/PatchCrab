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
    ErrorIo => "설정/상태 입출력 오류: {detail}",
    ErrorJson => "JSON 직렬화 오류: {detail}",
    ErrorInvalidInput => "잘못된 입력: {detail}",
    ErrorNotFound => "프로그램 ID를 찾지 못함: {detail}",
    ErrorCommand => "외부 명령 오류: {detail}",
    ErrorGithub => "GitHub API 오류: {detail}",
    // 상태 판정
    AppIgnored => "프로그램 무시됨",
    InstalledVersionUnavailable => "설치된 버전을 확인할 수 없음",
    VersionSkipped => "버전 {version} 건너뜀",
    ReleaseTooRecent => "릴리스 후 {age}일 경과 (최소 {min_days}일 미만)",
    GithubReleaseAvailable => "GitHub 새 릴리스 있음",
    GithubReleaseAvailableCached => "GitHub 새 릴리스 있음 (호출 한도로 캐시 표시)",
    WingetUpgradeAvailable => "winget 업그레이드 있음",
    UpToDateLastResult => "최신 (호출 한도로 마지막 확인 결과 표시)",
    UpToDate => "최신",
    VersionIncomparable => "버전 비교 불가 ({reason})",
    WingetCandidateVersionUnknown => "현재 버전 미확인 (winget 업그레이드 후보)",
    GithubReleaseNotChecked => "GitHub 릴리스 확인 필요",
    StrongCandidateFound => "유력한 GitHub 저장소 후보 있음",
    GameLauncherItem => "게임 런처 설치 항목",
    WingetCheckFailed => "winget 확인 오류 ({detail})",
    InstalledVersionUnknown => "설치된 버전 미확인",
    WingetUpToDate => "winget 기준 최신",
    NoUpdateSource => "연결된 업데이트 출처 없음",
    WingetIdNotMatched => "확정한 winget ID({package_id})가 설치된 프로그램과 맞지 않음",
    WingetIdCheckFailed => "확정한 winget ID({package_id})를 조회하지 못함",
    ReleaseVersionFormatDiffers => "설치 버전({installed})과 릴리스 버전({latest})의 형식이 달라 비교하지 못함",
    TagPackageRequired => "저장소에 패키지가 {count}개 있어 비교할 패키지를 골라야 함",
    TagPackageNoRelease => "패키지 {package}의 릴리스를 찾지 못함",
    WingetIdInvalid => "winget ID는 `게시자.이름` 형식이어야 함: {package_id}",
    WingetIdNotLinkable => "winget이 이미 연결했거나 설치 등록 정보가 없는 프로그램이라 winget ID를 확정할 수 없음: {name}",
    TagPackageInvalid => "패키지 이름 형식이 올바르지 않음: {package}",
    TagPackageNeedsRepo => "GitHub 저장소를 연결한 프로그램만 비교할 패키지를 고를 수 있음: {name}",
    ReceivedOnlyDownloads => "Downloads 폴더의 실행 파일만 받은 파일 묶음에서 꺼낼 수 있음: {name}",
    UninstallPlanDrifted => "삭제 계획을 만든 뒤 프로그램이나 파일이 바뀜. 계획을 다시 확인해야 함",
    UninstallAppRunning => "실행 중이라 삭제하지 않음({processes}). 프로그램을 닫은 뒤 다시 시도",
    UninstallNoMethod => "이 프로그램을 삭제하는 방법을 찾지 못함",
    UninstallBlockedSelf => "AppKeep 자신은 여기에서 삭제할 수 없음",
    UninstallBlockedReceived => "받은 파일은 삭제하지 않음. 필요하면 파일 탐색기에서 직접 삭제",
    UninstallBlockedDriver => "드라이버를 지우면 장치가 동작하지 않을 수 있어 막음",
    UninstallBlockedRuntime => "다른 프로그램이 함께 쓰는 런타임이라 막음",
    UninstallBlockedWindows => "Windows 구성 요소라 막음",
    UninstallBlockedNoRemove => "설치 등록 정보에 제거 금지로 표시되어 있음",
    UninstallBlockedFolder => "다른 파일까지 옮길 수 있는 폴더라 막음: {path}",
    UninstallSharedFolder => "같은 폴더에 다른 프로그램이 있어 막음: {name}",
    UninstallNoUninstaller => "등록된 제거 프로그램이 없음",
    UninstallUninstallerMissing => "등록된 제거 프로그램 파일을 찾지 못함",
    UninstallAlreadyGone => "이미 삭제되었거나 옮겨져 찾지 못함",
    UninstallToolCommand => "{manager} 도구는 삭제 명령을 복사해 터미널에서 실행",
    UninstallDone => "삭제된 것을 확인함",
    UninstallDoneReboot => "삭제된 것을 확인함. 남은 파일은 다시 시작하면 정리됨",
    UninstallMovedToRecycleBin => "휴지통으로 옮긴 것을 확인함",
    UninstallCancelled => "취소하여 삭제하지 않음",
    UninstallRebootToFinish => "다시 시작해야 삭제가 끝남. 아직 목록에 있음",
    UninstallStillListed => "아직 설치되어 있음(종료 코드 {exit_code}). 제거 창에서 취소했거나 제거하지 못함",
    UninstallStillRunning => "제거 창이나 관련 프로그램이 아직 실행 중이라 결과를 확인하지 못함. 실행 중인 창은 그대로 둠",
    NextFinishUninstaller => "제거를 마친 뒤 새로 확인을 실행해 목록에서 없어졌는지 확인",
    UninstallNotVerified => "제거 명령은 끝났으나 삭제되었는지 확인하지 못함: {detail}",
    UninstallRecycleFailed => "휴지통으로 옮기지 못함: {path} (코드 {code})",
    UninstallPartlyMoved => "일부 파일이 남아 있음: {path}",
    NextUninstallAgain => "계획을 다시 만들어 시도하거나 Windows 설정의 설치된 앱에서 삭제",
    RecycleNoBin => "이 드라이브에는 휴지통이 없어 되돌릴 수 없으므로 옮기지 않음",
    RecycleTurnedOff => "휴지통을 쓰지 않도록 설정되어 있어 옮기지 않음",
    RecycleTooLarge => "휴지통 최대 용량보다 커서 옮기지 않음",
    RecyclePathTooLong => "경로가 260자를 넘어 휴지통으로 옮길 수 없음",
    ReceivedInstaller => "Downloads에 받은 설치 파일",
    ReceivedCopy => "다른 위치에 설치된 프로그램의 받은 파일",
    // 버전 비교
    InstalledVersionProblem => "설치 버전 {reason}",
    LatestVersionProblem => "최신 버전 {reason}",
    VersionNoNumbers => "버전 숫자 없음",
    VersionNumberOverflow => "버전 숫자 오버플로({raw})",
    VersionRevisionUnreadable => "개정 번호 파싱 실패({raw})",
    VersionNonstandard => "비표준 버전 형식({raw})",
    VersionUpperBound => "상한 범위 표기({raw})",
    VersionUnknown => "버전 미확인",
    VersionEmpty => "빈 버전 문자열",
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
    RiskZeroMinorVersion => "0.x 마이너 변경: 0.{from} → 0.{to}",
    RiskMajorVersion => "주 버전 변경: {from} → {to}",
    RiskDevTool => "개발 도구",
    RiskUserSet => "사용자 직접 지정 (자동 판정: {tier})",
    // 설치 구분 · 저장소 후보
    InstallGeneric => "설치됨",
    InstallSystem => "시스템 설치",
    InstallUser => "사용자 설치",
    InstallPortable => "무설치",
    InstallPortableFolder => "무설치 · {folder}",
    InstallWithExtra => "{base} · {extra}",
    MatchQuerySimilar => "검색어 유사",
    MatchNamePartial => "저장소명 부분 일치",
    MatchNameOnly => "저장소명만 일치 (게시자·설치 버전 미일치)",
    MatchNameVersionHistory => "저장소명·설치 버전 이력 일치",
    MatchNamePublisher => "저장소명·게시자 일치",
    MatchNamePublisherVersion => "저장소명·게시자·설치 버전 일치",
    MatchNameNoRelease => "저장소명 일치하나 릴리스 없음",
    MatchArchived => "보관된 저장소",
    // 목록 · 확인 · 등록
    ScanRequired => "먼저 scan 또는 check를 실행하세요",
    UpdateScanRequired => "먼저 scan 또는 check를 실행하세요.",
    InventoryMissing => "인벤토리가 없습니다.",
    InventoryUpdateFailed => "인벤토리를 갱신하지 못함",
    NothingToLink => "연결할 항목이 없음",
    RepoFormatInvalid => "저장소 형식은 owner/repo여야 함: {repo}",
    RegisterFailed => "직접 등록 항목 생성 실패",
    UnregisterManualOnly => "직접 등록한 무설치 프로그램만 등록 해제할 수 있음",
    NoteTooLong => "메모는 {max}자 이하만 저장 가능함 (입력 {count}자)",
    PathNotFound => "경로를 찾지 못함: {path}",
    RegisterExeOrFolderOnly => "실행 파일(.exe) 또는 폴더만 직접 등록할 수 있음",
    FolderHasNoExe => "폴더에서 실행 파일(.exe)을 찾지 못함: {path}",
    AsyncTaskFailed => "비동기 작업 실패: {detail}",
    RateLimitKeptPrevious => "GitHub API 호출 한도에 도달하여 일부 항목은 마지막 확인 결과를 유지함",
    OriginSaveFailed => "출처 기록 저장 실패: {detail}",
    OriginRecordsBackupFailed => "손상된 출처 기록 파일을 보관하지 못해 덮어쓰지 않음: {detail}",
    OriginRecordsCorrupt => "출처 기록 파일이 손상되어 {backup_name}로 보관하고 새로 시작함 ({detail})",
    OriginRecordsReadFailed => "출처 기록 파일을 읽지 못해 기존 파일을 유지하고 저장을 건너뜀: {detail}",
    OriginRecordsUnreadable => "origin-records.json 파싱 실패: {detail}",
    // 진행 표시
    ProgressSuggestWait => "검색 한도 초기화 대기 중 ({seconds}초 남음)",
    ProgressSuggest => "{current}/{total} 검색 중: {name}",
    ProgressSecurity => "npm · PyPI 최신 버전과 보안 자료를 확인하는 중...",
    ProgressCheckingRepos => "GitHub 저장소 {count}개를 확인하는 중...",
    ProgressAnonymous => "GitHub 비인증 모드로 확인함 (호출 한도가 낮음)",
    ProgressTokenUsed => "GitHub 인증 토큰을 메모리에서 사용함 (gh auth token)",
    ProgressListing => "설치된 프로그램 목록을 검색하는 중...",
    ProgressInstallerOpen => "설치 프로그램을 여는 중 (취소 불가)...",
    ProgressReplace => "새 파일로 교체하는 중 (취소 불가)...",
    ProgressBackup => "기존 폴더를 백업하는 중...",
    ProgressVerify => "파일 해시와 서명을 검증하는 중...",
    ProgressDownload => "{file} 다운로드 중...",
    ProgressPostVerify => "설치된 버전을 다시 확인하는 중...",
    ProgressWingetRun => "winget으로 {package_id} 업데이트 실행 중 (취소 불가)...",
    ProgressPreflight => "계획 일치 여부와 안전 조건을 확인하는 중...",
    // winget 조회
    WingetExitCode => "종료 코드 {code}: {detail}",
    WingetLaunchFailed => "winget 실행 실패({exe}): {detail}",
    WingetUpgradeListFailed => "winget 업그레이드 목록 조회 오류: {detail}",
    WingetListFailed => "winget 전체 목록 조회 오류: {detail}",
    WingetUpgradesMissing => "winget 업그레이드 목록에서 Available Upgrades 값을 파싱하지 못함",
    WingetFieldsMissing => "winget 상세 필드 형식이 예상과 다름: 기준 필드를 찾지 못함",
    WingetHeaderMissing => "winget 출력 형식이 예상과 다름: 구조화 항목 헤더를 찾지 못함",
    WingetBothFailed => "{first} | {second}",
    // GitHub 조회
    GithubApiHttpsOnly => "GitHub API 주소는 https://만 허용함",
    GithubRateLimitedReset => "GitHub 호출 한도 초과 (초기화: {reset_at})",
    GithubRateLimited => "GitHub 호출 한도 초과",
    SearchRateLimitedReset => "GitHub 검색 호출 한도 초과 (초기화: {reset_at})",
    SearchRateLimited => "GitHub 검색 호출 한도 초과",
    HttpClientFailed => "HTTP 클라이언트 생성 실패: {detail}",
    UrlInvalid => "잘못된 URL: {detail}",
    UrlHttpsOnly => "보안 정책상 https:// 주소만 허용함",
    RedirectLocationMissingStatus => "리다이렉트 위치 헤더 없음 ({status})",
    RedirectLocationMissing => "리다이렉트 위치 헤더 없음",
    RedirectUrlInvalid => "리다이렉트 URL 오류: {detail}",
    RedirectLimit => "리다이렉트 횟수 초과",
    RepoResponseUnreadable => "저장소 응답 파싱 실패: {detail}",
    RepoNotFound => "저장소를 찾지 못함 (HTTP 404)",
    ReleaseResponseUnreadable => "릴리스 응답 파싱 실패: {detail}",
    ReleaseListUnreadable => "릴리스 목록 파싱 실패: {detail}",
    SearchResponseUnreadable => "검색 응답 파싱 실패: {detail}",
    TagReleaseUnreadable => "태그 릴리스 파싱 실패: {detail}",
    ChecksumHttpError => "체크섬 파일 응답 오류 (HTTP {status})",
    ChecksumTooLarge => "체크섬 파일 크기가 상한을 초과함",
    ChecksumEncodingInvalid => "체크섬 파일 인코딩 오류",
    ChecksumRedirectLimit => "체크섬 다운로드 리다이렉트 횟수 초과",
    RateLimitedShowingLast => "GitHub API 호출 한도 초과 — 마지막 확인 결과를 표시함",
    RateLimitedNoCache => "GitHub API 호출 한도 초과 (이전 캐시 없음)",
    ErrorShowingCache => "{detail} (마지막 캐시 표시)",
    HttpStatus => "HTTP {status}",
    // 배포 파일
    AssetGenericWindows => "일반 Windows 후보",
    AssetMsiInstaller => "MSI 설치 파일",
    AssetInstaller => "설치 파일",
    AssetExecutable => "실행 파일",
    AssetMsiDiffersExe => "MSI 설치 파일 · 현재 EXE와 다름",
    AssetInstallerSameFormat => "설치 파일 · 현재 형식 일치",
    AssetExecutableDiffersMsi => "실행 파일 · 현재 MSI와 다름",
    AssetExeDiffersMsi => "EXE 설치 파일 · 현재 MSI와 다름",
    AssetMsiSameFormat => "MSI 설치 파일 · 현재 형식 일치",
    AssetSingleExe => "단일 실행 파일",
    AssetPortableArchive => "무설치 압축",
    InstallerMsiOverExe => "현재 EXE 설치 파일로 설치되어 있지만 MSI 파일이 선택되었습니다. 설치 형식이 달라 프로그램이 두 개로 중복 설치될 수 있습니다.",
    InstallerExeOverMsi => "현재 MSI로 설치되어 있지만 EXE 파일이 선택되었습니다. 설치 형식이 달라 프로그램이 두 개로 중복 설치될 수 있습니다.",
    AssetVersionMismatch => "배포 파일 버전({asset_version})이 릴리스 버전({release_version})과 다릅니다. 파일 내용을 확인한 뒤 진행하세요.",
    AssetNotNewer => "배포 파일 버전({asset_version})이 현재 설치 버전({installed_version}) 이하입니다. 새 버전 파일이 올라오지 않았으므로 실행을 차단했습니다.",
    AssetVersionMismatchShort => "배포 파일 버전이 릴리스 버전과 다릅니다.",
    AssetNotNewerShort => "배포 파일 버전이 현재 설치 버전 이하입니다.",
    AssetNotRunnable => "선택한 파일은 직접 실행할 수 없는 형식입니다.",
    AssetStateNotRunnable => "실행할 수 없는 배포 파일 상태입니다.",
    AssetNotRunnableDownload => "선택한 파일은 직접 실행할 수 없는 형식입니다. 릴리스 페이지에서 직접 받아 설치하세요.",
    AssetNotFound => "지정한 배포 파일을 찾지 못함: {file}",
    OnlyArchivesDownload => "직접 실행할 수 있는 설치 파일(.exe/.msi)이 없고 압축 파일만 제공됩니다. 릴리스 페이지에서 직접 받아 설치하세요.",
    NoWindowsAssetCheck => "받을 수 있는 Windows 배포 파일이 없습니다. 릴리스 페이지에서 직접 확인하세요.",
    NoWindowsAsset => "받을 수 있는 Windows 배포 파일이 없습니다.",
    ChecksumWingetManifest => "winget 매니페스트 해시 검증",
    ChecksumGithubDigest => "GitHub 릴리스 digest",
    ChecksumMissingConfirm => "SHA-256 검증 정보를 찾지 못했습니다. 진행하려면 별도 확인이 필요합니다.",
    LocallyModified => "설치된 실행 파일이 같은 버전의 공식 배포 파일과 다릅니다. 직접 수정한 프로그램이라면 '덮어쓰지 않음' 보호를 권장합니다.",
    OwnerChange => "{from} → {to}",
    OwnerPrevious => "이전 소유자",
    // 계획 · 되돌리기
    PlanNotFound => "업데이트 계획을 찾지 못함: {plan_id}",
    ToolUpdateUnavailable => "새 버전이 없거나 공개 저장소에서 설치한 도구가 아니어서 앱에서 업데이트할 수 없음: {name}",
    ToolManagerMissing => "PATH에서 {manager} 명령을 찾지 못함",
    ToolLaunchFailed => "{manager} 명령을 실행하지 못함: {detail}",
    ToolListFailed => "{manager} 도구 목록을 다시 읽지 못함",
    ToolAdminRequired => "설치 위치를 바꾸려면 관리자 권한이 필요함",
    NextReopenAsAdmin => "AppKeep을 관리자 권한으로 다시 실행하거나 명령을 복사해 관리자 터미널에서 실행",
    ChecksumPackageIndex => "{manager} 저장소의 체크섬",
    ProgressToolRun => "{manager} 설치 명령 실행 중 ({name} {version})",
    ResultToolMissing => "설치 위치에서 도구를 찾지 못함",
    ResultToolChanged => "목록을 만든 뒤 설치된 버전이나 설치 방식이 바뀜",
    ResultToolFailed => "설치 명령이 실패함(종료 코드 {exit_code}). 다시 확인한 설치 버전: {installed}. {detail}",
    ResultToolGone => "설치 명령이 실패했고 도구를 찾지 못함(종료 코드 {exit_code}). {detail}",
    NextToolRetry => "네트워크와 권한을 확인한 뒤 다시 시도하거나 명령을 복사해 터미널에서 실행",
    RollbackToolChanged => "업데이트한 뒤 버전이 다시 바뀌어 되돌릴 수 없음. 설치된 버전: {installed}, 업데이트한 버전: {updated}",
    RollbackToolFailed => "이전 버전을 다시 설치하지 못함. 설치된 버전: {installed}. {detail}",
    NoUpdateSourceFor => "연결된 업데이트 출처가 없음: {name}",
    SelectAtLeastOne => "업데이트할 프로그램을 1개 이상 선택하세요.",
    UserPortableAdminBlocked => "사용자 범위 포터블(winget) 프로그램은 관리자 권한에서 업데이트할 수 없습니다. AppKeep을 닫고 일반 권한으로 다시 열거나 이번에 제외하세요.",
    UserPortableAdminRefused => "사용자 범위 포터블(winget) 프로그램은 관리자 권한에서 업데이트할 수 없습니다.",
    BackupAlreadyUsed => "이미 되돌리기를 완료한 백업입니다: {backup_id}",
    NoBackupFor => "되돌릴 백업이 없음: {app_id}",
    BackupOrderRequired => "파일 섞임을 막기 위해 가장 최근 백업({backup_id})부터 차례로만 되돌릴 수 있습니다.",
    BackupNotFound => "되돌릴 백업을 찾지 못함: {backup_id}",
    RollbackHistoryFailed => "되돌리기는 완료되었지만 기록 저장에 실패했습니다: {detail}",
    RolledBack => "백업에서 이전 버전으로 되돌렸습니다.",
    RollbackRestoreFailed => "되돌리기 실패 및 직전 상태 복원 실패: {detail} / 직전 복원 오류: {guard_detail} / 백업 위치: {backup_path} / 직전 상태 위치: {guard_path}",
    RollbackRestored => "되돌리기 도중 실패하여 되돌리기 전 상태로 복원했습니다: {detail}",
    RollbackAppRunning => "프로그램이 실행 중이라 되돌릴 수 없습니다: {processes}. 직접 닫은 뒤 다시 시도하세요.",
    RollbackLocationDiffers => "백업 대상 위치({backup_path})가 현재 프로그램 위치({app_path})와 달라 되돌리기를 차단했습니다.",
    RollbackLocationUnknown => "현재 프로그램 설치 위치를 확인할 수 없어 되돌리기를 중단했습니다.",
    HistoryCorruptPreserved => "기존 기록 파일이 손상되어 별도 보존했습니다: {path}",
    HistorySaveFailed => "업데이트 결과는 완료되었지만 기록 저장에 실패했습니다: {detail}",
    VersionRecordFailed => "적용된 버전 기록 저장에 실패했습니다: {detail}",
    // 업데이트 결과
    ResultUpdateFailed => "업데이트 실패 (종료 코드 {exit_code})",
    ResultInstallNotFinished => "설치가 끝나지 않음(취소했거나 실패함, 종료 코드 {exit_code})",
    ResultVersionNotConfirmed => "실행은 끝났지만 설치된 버전이 새 버전으로 확인되지 않았습니다.",
    ResultVersionConfirmed => "설치된 버전이 새 버전으로 확인되었습니다.",
    ResultRebootToFinish => "업데이트를 마쳤지만 적용을 위해 PC 재부팅이 필요합니다.",
    ResultHashMismatch => "실행 파일에 버전 정보가 없고 설치된 주 실행 파일의 SHA-256이 배포 파일과 일치하지 않아 업데이트를 확정하지 못했습니다.",
    ResultHashConfirmed => "실행 파일에 버전 정보가 없어 검증된 배포 파일의 주 실행 파일 SHA-256 일치로 업데이트를 확인했습니다.",
    ResultNoVersionNoChecksum => "실행 파일에 버전 정보가 없고 배포 파일의 체크섬 검증도 없어 새 버전 적용을 자동으로 확정하지 못했습니다.",
    ResultInstallCancelled => "사용자가 설치 또는 관리자 권한 요청을 취소했습니다.",
    ResultFormatNotRunnable => "실행할 수 없는 파일 형식입니다.",
    ResultReplaceRestoreFailed => "교체 실패 및 자동 복원 실패: {cause} (복원 오류: {restore_error})",
    ResultReplacePrecheckFailed => "교체 준비 실패 (대상 파일 변경 없음): {cause}",
    ResultCancelledBeforeReplace => "사용자가 파일 교체 직전에 취소했습니다.",
    ResultBackupFailed => "백업 생성 실패: {detail}",
    ResultExeNameUnknown => "교체할 기존 실행 파일 이름을 확인할 수 없어 단일 실행 파일 교체를 중단했습니다.",
    ResultArchiveSignerChanged => "압축 안의 실행 파일 서명자가 기존 프로그램과 다르거나 서명이 사라졌습니다.",
    ResultPortablePathUnknown => "무설치 프로그램 경로를 확인할 수 없습니다.",
    ResultCancelledBeforeApply => "사용자가 적용 전에 취소했습니다.",
    ResultSignerChanged => "새 배포 파일의 서명자가 기존 프로그램과 다르거나 서명이 사라졌습니다.",
    ResultNoAssetToDownload => "다운로드할 배포 파일이 없습니다.",
    ResultWingetFailed => "winget 업데이트 실패 (종료 코드 {exit_code} / 0x{code})",
    ResultRebootToFinishCode => "업데이트를 마쳤지만 적용을 위해 PC 재부팅이 필요합니다 (0x{code}).",
    ResultInstallerTypeMismatch => "현재 설치된 방식과 새 패키지의 설치 형식이 달라 winget으로 자동 업데이트할 수 없습니다 (0x8A15008E).",
    ResultAdminRefused => "관리자 권한으로 실행 중이어서 winget이 이 프로그램의 업데이트를 거부했습니다 (0x{code}).",
    ResultInstallInProgress => "다른 설치 작업이 이미 진행 중입니다 (0x8A150102).",
    ResultInUse => "프로그램 또는 파일이 사용 중이어서 업데이트하지 못했습니다 (0x{code}).",
    ResultRebootBeforeInstall => "이전 작업으로 인한 재부팅이 필요해 설치를 시작하지 못했습니다 (종료 코드 0x8A15010A).",
    ResultCancelledPermission => "사용자가 업데이트 또는 권한 요청을 취소했습니다.",
    ResultWingetIdMissing => "정확한 winget 패키지 ID가 없습니다.",
    ResultAppRunning => "프로그램이 실행 중입니다: {processes}",
    ResultUnverified => "SHA-256 검증 정보가 없어 자동 실행을 차단했습니다.",
    ResultAssetAmbiguous => "설치할 배포 파일 후보가 여러 개이거나 모호해 선택이 필요합니다.",
    ResultRecentRelease => "최소 경과일 미만(새로 나옴) 릴리스입니다.",
    ResultOwnerChanged => "저장소 소유자가 변경된 프로그램입니다.",
    ResultProtected => "덮어쓰지 않음으로 보호된 프로그램입니다.",
    ResultPlanDrifted => "계획을 만든 뒤 버전·배포 파일·해시 정보가 바뀌어 실행하지 않았습니다.",
    ResultCancelledBeforeRun => "사용자가 실행 전에 취소했습니다.",
    ResultAppMissing => "인벤토리에서 프로그램을 찾지 못했습니다.",
    ResultConfigKept => "{summary} 기존 설정 파일 {count}개를 유지했습니다.",
    WingetRunFailed => "winget 실행 실패: {detail}",
    InstallerLaunchFailed => "설치 파일 실행 실패: {detail}",
    InstallerTaskFailed => "설치 실행 작업 실패: {detail}",
    TempFolderFailed => "임시 폴더 생성 실패: {detail}",
    FilePrepareFailed => "파일 준비 실패: {detail}",
    InstallerExitCodeFailed => "설치 종료 코드 조회 실패 (오류 코드 {code})",
    InstallerWaitFailed => "설치 프로세스 대기 실패 (코드 {code})",
    InstallerHandleMissing => "설치 프로세스 핸들을 받지 못해 종료 코드를 확인할 수 없습니다.",
    InstallerLaunchFailedCode => "설치 파일 실행 실패 (Windows 오류 코드 {code})",
    ComInitFailed => "COM 초기화 실패 (HRESULT 0x{code})",
    InstallerWindowsOnly => "Windows에서만 설치 파일 실행을 지원함",
    // 다음 조치
    NextCheckPermission => "프로그램을 닫고 권한을 확인한 뒤 다시 시도하세요.",
    NextRetryInstall => "설치 창에서 취소했다면 다시 시도하고, 실패했다면 프로그램 종료 여부와 권한을 확인하세요.",
    NextCheckFolderRollback => "설치 폴더의 실행 파일 상태를 확인하고 필요하면 되돌리기를 실행하세요.",
    NextCheckVersionManually => "목록을 새로 확인하거나 프로그램을 열어 버전을 직접 확인하세요.",
    NextCheckAdminApproval => "관리자 권한 승인 여부와 설치 파일 상태를 확인하세요.",
    NextRestoreManually => "백업 폴더({backup_path}\\payload)의 파일을 대상 위치({target_path})로 직접 복사해 복원하세요.",
    NextCheckClosed => "프로그램이 닫혀 있는지 확인하고 다시 시도하세요.",
    NextCheckAssetLayout => "배포 파일 구성과 기존 실행 파일 이름을 확인하세요.",
    NextCheckDisk => "디스크 여유 공간과 권한을 확인하세요.",
    NextCheckExeLocation => "프로그램 폴더의 실행 파일 위치를 확인한 뒤 다시 스캔하세요.",
    NextArchiveRejected => "보안 기준을 통과하지 못한 압축 파일이므로 릴리스 페이지를 확인하세요.",
    NextCheckLocation => "프로그램 위치를 확인한 뒤 목록을 새로 확인하세요.",
    NextCheckSource => "배포 출처와 릴리스 공지를 직접 확인하세요.",
    NextMaybeTampered => "손상되었거나 변조된 파일일 수 있으므로 배포 페이지를 확인하세요.",
    NextCheckNetwork => "네트워크 상태를 확인한 뒤 다시 시도하세요.",
    NextCheckPermissionNetwork => "프로그램을 닫고 권한과 네트워크 상태를 확인한 뒤 다시 시도하세요.",
    NextRestartPc => "작업을 저장한 뒤 PC를 다시 시작하세요.",
    NextUpdateManually => "기존 설치 방식을 확인한 뒤 릴리스 페이지나 공식 설치 파일로 직접 업데이트하세요.",
    NextReopenNormal => "AppKeep을 닫은 뒤 일반 권한으로 다시 열어 업데이트를 실행하세요.",
    NextWaitInstall => "진행 중인 설치가 끝난 뒤 다시 시도하세요.",
    NextCloseAllAndRetry => "실행 중인 프로그램과 관련 창을 모두 닫은 뒤 다시 시도하세요.",
    NextRebootAndRetry => "작업을 저장하고 PC를 재부팅한 뒤 업데이트를 다시 실행하세요.",
    NextCheckWinget => "winget 설치 상태를 확인하세요.",
    NextRefreshList => "목록을 새로 확인하세요.",
    NextCloseApp => "강제 종료하지 않습니다. 프로그램을 직접 닫은 뒤 다시 확인하세요.",
    NextAllowUnverified => "릴리스 페이지를 확인한 뒤 별도 확인 옵션(--allow-unverified)을 지정하세요.",
    NextAllowVersionMismatch => "파일 내용을 확인한 뒤 별도 확인 옵션(--allow-version-mismatch)을 지정하세요.",
    NextSelectAsset => "확인 화면 또는 --asset 옵션으로 사용할 파일을 고르세요.",
    NextAllowRecent => "경과일을 확인한 뒤 별도 확인 옵션(--allow-recent)을 지정하세요.",
    NextAllowOwnerChange => "변경된 소유자를 확인한 뒤 별도 확인 옵션(--allow-owner-change)을 지정하세요.",
    NextAllowProtected => "보호를 해제하거나 --allow-protected 옵션으로 명시 확인하세요.",
    NextCheckNewAsset => "릴리스 페이지에 새 버전 파일이 올라왔는지 확인하세요.",
    NextInstallFromReleasePage => "릴리스 페이지에서 직접 받아 설치하세요.",
    NextOpenReleasePage => "릴리스 페이지를 직접 열어 확인하세요.",
    NextReopenOrExclude => "AppKeep을 닫은 뒤 일반 권한으로 다시 열거나 이 항목을 제외하고 진행하세요.",
    NextRecreatePlan => "새로 확인 후 업데이트 계획을 다시 생성하세요.",
    NextReplan => "목록을 새로 확인한 뒤 다시 계획을 세우세요.",
    NextWithWarning => "{action} ({warning})",
    // 다운로드 · 압축 검증
    ZipTotalTooLarge => "보안 위반: 압축 해제 총 크기가 한도를 초과함",
    ZipSymlinkPath => "보안 위반: 심볼릭 링크 경로 차단",
    ZipEntryTooLarge => "보안 위반: 비정상적으로 큰 압축 해제 크기 차단",
    ZipPathInvalid => "보안 위반: 잘못된 압축 경로 ({path})",
    ZipSymlink => "보안 위반: 압축 내 심볼릭 링크 차단 ({path})",
    ZipPathEscape => "보안 위반: 압축 내 경로 탈출 시도 차단 ({path})",
    ZipNameUnreadable => "압축 항목 이름 읽기 실패: {detail}",
    ZipEntryUnreadable => "압축 항목 읽기 실패: {detail}",
    ZipTooManyFiles => "압축 파일 항목 수가 한도({max})를 초과함",
    ZipOpenFailed => "ZIP 파일 열기 실패: {detail}",
    HashMismatchDeleted => "SHA-256 검증 불일치로 파일을 삭제함 (기대 {expected}, 실제 {actual})",
    DownloadInterrupted => "다운로드 중단됨: {detail}",
    DownloadRedirectLimit => "다운로드 리다이렉트 횟수 초과",
    DownloadHttpError => "다운로드 응답 오류 (HTTP {status})",
    DownloadRedirectInvalid => "리다이렉트 주소 오류: {detail}",
    DownloadConnectFailed => "다운로드 연결 실패: {detail}",
    DownloadCancelled => "다운로드가 취소되었습니다.",
    DownloadClientFailed => "다운로드 클라이언트 생성 실패: {detail}",
    DownloadHttpsOnly => "보안상 https:// 다운로드 주소만 허용함",
    DownloadUrlInvalid => "잘못된 다운로드 주소: {detail}",
    // 백업 · 파일 교체
    BackupRelativePathFailed => "상대 경로 계산 실패: {detail}",
    BackupPathEmpty => "빈 백업 상대 경로: {path}",
    BackupPathUnsafe => "안전하지 않은 백업 상대 경로: {path}",
    BackupPathAbsolute => "절대 경로가 백업 목록에 포함됨: {path}",
    BackupPathInvalid => "잘못된 백업 상대 경로: {path}",
    BackupDeleteOutsideRoot => "백업 루트 밖 경로 삭제 시도를 차단함: {path}",
    RestoreVerifyFileFailed => "복원 뒤 크기·SHA-256 검증 실패 ({path})",
    BackupSourceFileMissing => "백업 원본 파일 누락: {path}",
    AddedFileDeleteFailed => "추가된 파일 삭제 확인 실패 ({path})",
    BackupListMissing => "백업에 교체된 파일 목록이 기록되어 있지 않아 안전하게 복원할 수 없습니다.",
    RestoreVerifyFailed => "복원 뒤 크기·SHA-256 검증이 백업 원본과 일치하지 않습니다.",
    BackupSourceMissing => "백업 원본 파일을 찾지 못함",
    TargetFileNameUnknown => "대상 파일 이름 확인 불가",
    FileCopyFailed => "파일 복사 실패 ({path}): {detail}",
    ReplaceFileError => "파일 교체 중 오류 발생 ({path})",
    FolderCreateFailed => "폴더 생성 실패 ({path}): {detail}",
    NewConfigCopyFailed => "새 기본 설정 파일 복사 실패: {detail}",
    NewConfigKeepFailed => "새 기본 설정 파일 보관 실패: {detail}",
    ReplaceListReadFailed => "교체 대상 파일 목록 확인 실패: {detail}",
    ReplaceListSaveFailed => "교체 목록 저장 실패: {detail}",
    TargetExeNameUnknown => "대상 실행 파일 이름 확인 불가",
    ReplaceExeAmbiguous => "새 배포 파일에 같은 이름의 실행 파일({file})이 {count}개 있어 안전하게 고를 수 없습니다.",
    ReplaceExeNotFound => "새 배포 파일에서 기존 실행 파일({file})과 일치하는 파일을 찾지 못했습니다.",
    ReplaceExeNameUnknown => "기존 실행 파일 이름을 알 수 없어 교체할 수 없습니다.",
    BackupFileNameUnknown => "백업 파일 이름 확인 불가",
    BackupDiskSpaceLow => "백업에 필요한 디스크 여유 공간이 부족합니다 (필요 약 {required_mb} MB, 남은 공간 {free_mb} MB).",
    BackupTargetMissing => "백업 대상 경로가 없음: {path}",
    ReplaceRolledBack => "교체 실패 (원래 상태로 복원됨): {cause}",
    ReplaceRestoreFailedPaths => "교체 실패 및 자동 복원 실패: {cause} / 복원 오류: {restore_error} / 백업 위치: {backup_path} / 대상 위치: {target_path}",
    InjectedFailure => "주입된 시험 실패 ({path})",
    // CLI
    CliInventoryRequired => "인벤토리가 없음. 먼저 scan 또는 check를 실행하세요",
    CliSkipVersionRequired => "건너뛸 버전을 지정하세요 (현재 확인된 최신 버전 없음)",
    CliAssetFormat => "여러 프로그램 선택 시 --asset 형식은 <id>=<파일명>이어야 함: {spec}",
    CliPlanMismatch => "계획 대상 불일치",
    CliSuggestPrivacy => "검색 대상 프로그램 이름이 GitHub 검색 API에 전송됨. 자동 연결하지 않으며 사용자가 검토 후 연결해야 함.",
    // 데스크톱
    DesktopCheckRequired => "먼저 새로 확인을 실행하세요.",
    DesktopInventoryMissing => "인벤토리를 불러오지 못했습니다.",
    DesktopInventoryUpdateFailed => "인벤토리를 갱신하지 못했습니다.",
    DesktopRepoFormat => "저장소 형식은 owner/repo 또는 https://github.com/owner/repo여야 합니다.",
    DesktopUrlInvalid => "올바르지 않은 주소입니다.",
    DesktopHttpsOnly => "보안상 https 주소만 열 수 있습니다.",
    DesktopBrowserFailed => "기본 브라우저로 주소를 열지 못했습니다.",
    DesktopWindowsOnly => "Windows에서만 지원되는 동작입니다.",
    DesktopSearchStateLocked => "검색 상태 잠금 실패",
    DesktopRunStateLocked => "실행 상태 잠금 실패",
    DesktopIconFailed => "아이콘 로드 작업 실패: {detail}",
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
}

/// 기존 JSON 문장 필드에 넣는 한국어 문장.
impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&fill(self.code.compat_template(), |name| {
            self.params.get(name).map(|p| match p {
                Param::Number(n) => n.to_string(),
                Param::Message(m) => m.to_string(),
                Param::Text(t) => t.clone(),
            })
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

impl From<crate::AppKeepError> for Param {
    fn from(v: crate::AppKeepError) -> Self {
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
