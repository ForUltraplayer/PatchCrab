# AppKeep CLI 레퍼런스

[README로 돌아가기](../README.md)

## 공통 규약

- 모든 명령의 표준 출력(stdout)에는 결과만 출력하고 진행 상황 · 경고 · 오류는 표준 오류(stderr)에 출력함
- 모든 명령이 전역 `--json`, `--lang <ko|en|ja>` 옵션을 지원하며 JSON 출력 최상위에 `schema_version: "2.0"`을 포함함
- 언어 선택 규칙과 `_i18n` 코드 필드는 아래 `언어 선택` · `JSON 문장 필드와 코드 필드` 절 참조
- 같은 프로그램은 실행할 때마다 동일한 안정적 `id`를 유지함
- 대화형 입력을 기다리지 않으며 종료 코드로 결과를 구분함
- 외부 릴리스 노트(`release.release_notes`), 소개(`descriptions`), 보안 공지 원문은 JSON에 `untrusted: true`와 경고 문구를 함께 담아 반환함
- 상태를 바꾸는 명령(`link`, `unlink`, `ignore`, `skip`, `protect`, `risk`, `note`, `origin-hide`, `register`, `unregister`, `dirs add`, `dirs remove`)은 모두 `--dry-run`을 지원함
- `show` · `list` JSON에 출처 요약(`origin`), 서명(`signature`), 설치 날짜(`installed_at`), 최초 발견일(`first_seen_at`), 메모(`note`), 외부 소개(`descriptions`), 출처 후보(`origin_candidates`), 숨김(`origin_hidden`), 직접 등록(`manual_registered`), 보관 여부(`github.archived`)를 포함함
- 브라우저 다운로드 기록과 방문 기록은 읽지 않음
- `--source github` · `--source winget` 필터는 GitHub · winget 동시 관리(`both`) 항목을 포함함(`--source both`는 기존 호환 유지)
- npm · uv 도구에는 `update`를 실행할 수 없으며, `show`의 `package.update_command`에 적힌 명령을 사용자가 직접 실행함
- `list --security`는 보안 정보가 있는 항목만 실제 공격에 쓰임, 취약함, 제작자가 적음, 확인 필요 순서로 표시하며 `security.fixed_by_update`가 있으면 받을 수 있는 업데이트로 해결되는 취약점임
- 업데이트 구분(`update_risk`)은 `easy`(영향 작음) · `one_by_one`(영향 보통) · `when_needed`(영향 큼) 3단계, 판정 이유, 주체(`auto` · `user`)를 `list` · `show` JSON에 포함함
- 미분류 프로그램은 JSON에서 `tier`가 `one_by_one`이고 `unclassified`가 `true`이며, 화면과 CLI에 `영향 모름`으로 표시함
- 드라이브 루트(예: `C:\`)를 탐색 폴더에 추가하면 실제 시스템 경로(`Windows`, `Program Files`, `Program Files (x86)`, `ProgramData`, `Users`, `$Recycle.Bin`, `System Volume Information`)를 제외하며, 해당 경로 안의 하위 폴더를 직접 추가한 경우에는 탐색함

## 종료 코드

| 코드 | 의미 |
|---|---|
| `0` | 정상 완료(업데이트 없음 또는 조회/변경 성공) |
| `1` | 일반 오류(입출력 · 네트워크 · 설정 오류) |
| `2` | 사용법 오류(잘못된 인자/옵션) |
| `3` | 지정한 프로그램 ID 미존재 |
| `10` | 업데이트 있음(`check` 또는 `list --outdated`에서 `outdated > 0`) |
| `11` | 사용자 확인 필요(계획 불일치 · 안전 게이트 미충족 · 사용자 취소) |
| `12` | 재부팅 필요(업데이트 적용 후 PC 재시작 필요) |
| `13` | 설치 버전 취약 프로그램 존재(`list --security` 전용 · `10` · `20`보다 우선) |
| `20` | 일부 확인/업데이트 실패(`10` · `11` · `12`보다 우선 · `list --security` 시 보안 자료 조회 실패) |

- 보안 자료 조회가 실패해도 `check`의 업데이트 확인은 계속하며 종료 코드를 바꾸지 않음
- 실패한 보안 자료 이름은 표준 오류(stderr)에 출력함

## 명령과 옵션

- 전역 옵션: `--json`(모든 명령에서 JSON 출력) · `--lang <ko|en|ja>`(표시 언어 지정)

| 명령 | 인자 · 옵션 | 설명 |
|---|---|---|
| `scan` | 없음 | 레지스트리 · winget · 무설치 폴더 · npm/uv 전역 도구 탐색 및 인벤토리 저장(네트워크 미호출) |
| `check` | `--id <ID>` · `--force` · `--no-rescan` | GitHub 릴리스 · winget 업그레이드 · 보안 자료 확인(`--force` 시 1시간 캐시 무시 및 ETag 조건부 재확인, `--no-rescan` 시 재스캔 생략) |
| `list` | `--outdated` · `--recent` · `--needs-check` · `--up-to-date` · `--untracked` · `--ignored` · `--unlinked` · `--unknown-origin` · `--status <값>` · `--security` · `--source <값>` · `--risk <값>` · `--query <검색어>` · `--limit <N>` | 저장된 인벤토리 필터링 출력(`--query`는 이름 · 게시자 · 저장소 · 패키지 ID · 메모 검색, `--unknown-origin`은 서명 없음 우선 정렬) |
| `show` | `<id>` | 상세 정보(버전 · 업데이트 구분 · 출처 근거 · 소유자 변경 · 서명 · 메모 · 소개 · 릴리스 노트 원문) 조회 |
| `suggest` | `<id>` 또는 `--all` · `--limit <N>` · `--force` · `--no-wait` | 미연결 프로그램 이름으로 GitHub 저장소 후보 검색(자동 연결 없음 · `--all`은 게임/드라이버/런타임/Windows 구성 요소 제외, 부분 저장 · 재개 지원, `--no-wait` 시 한도 도달 즉시 부분 저장 후 중단) |
| `link` | `<id> <owner/repo>` · `--dry-run` | GitHub 저장소 수동 연결 |
| `unlink` | `<id>` · `--dry-run` | GitHub 저장소 연결 해제 및 자동 연결 억제 |
| `ignore` | `<id>` · `--undo` · `--dry-run` | 프로그램 무시 목록 추가 또는 해제(`--undo`) |
| `skip` | `<id> [version]` · `--clear` · `--dry-run` | 특정 버전 건너뛰기(버전 생략 시 현재 확인된 최신 버전) 또는 해제(`--clear`) |
| `update` | `<id>...` · `--plan <plan_id>` · `--yes` · `--asset <파일명 또는 id=파일명>` · `--allow-unverified` · `--allow-owner-change` · `--allow-protected` · `--allow-recent` · `--allow-version-mismatch` · `--progress-json` | 기본은 실행하지 않고 계획(`plan_id`) 발급(전체 일괄 옵션 없음) · `--plan`과 `--yes` 지정 시 일치 확인 후 실행(`--progress-json`은 stderr 한 줄 JSON, `--allow-version-mismatch`로도 설치 버전 이하 차단은 우회 불가) |
| `rollback` | `<id>` · `--backup <backup_id>` · `--dry-run` | 무설치 프로그램 백업 복원(가장 최근 백업부터 순서대로만 복원 가능) |
| `protect` | `<id>` · `--undo` · `--dry-run` | 직접 수정한 프로그램의 `덮어쓰지 않음` 보호 추가 또는 해제(`--undo`) |
| `risk` | `<id> [<tier> \| --reset]` · `--dry-run` | 업데이트 구분 단계 수동 지정 또는 자동 판정 복원(`--reset`) |
| `history` | `--id <ID>` · `--limit <N>` | 업데이트 및 되돌리기 기록 조회 |
| `dirs` | `list`(기본) · `add <path> [--dry-run]` · `remove <path> [--dry-run]` | 무설치(포터블) 탐색 폴더 조회 · 추가 · 제거 |
| `note` | `<id> [<text> \| --clear]` · `--dry-run` | 한 줄 메모(200자 이하) 저장 또는 삭제(`--clear`) |
| `origin-hide` | `<id>` · `--undo` · `--dry-run` | 출처 모름 묶음에서만 숨김 또는 해제(`--undo` · 기존 `ignore`와 분리) |
| `register` | `<path>` · `--name <이름>` · `--repo <owner/repo>` · `--dry-run` | 실행 파일(`.exe`) 또는 폴더를 무설치 프로그램으로 직접 등록(파일 미이동 · 미실행 · 미삭제, 중복 시 기존 항목 반환) |
| `unregister` | `<id>` · `--dry-run` | 직접 등록한 무설치 프로그램을 AppKeep 목록에서만 해제(파일 삭제 없음) |

### 필터 인자 값

| 옵션 | 허용 값 | 비고 |
|---|---|---|
| `--status` | `outdated` · `recent` · `needs-check` · `up-to-date` · `untracked` · `ignored` | `list` 상태 필터 |
| `--source` | `github` · `winget` · `both` · `unmanaged` · `npm` · `uv` | `github` · `winget`은 `both` 포함 |
| `--risk` | `easy`(영향 작음) · `one-by-one` 또는 `one_by_one`(영향 보통 · 모름) · `when-needed` 또는 `when_needed`(영향 큼) | 밑줄 형식 별칭 허용 |
| `risk <tier>` | `easy`(영향 작음) · `one-by-one` 또는 `one_by_one`(영향 보통) · `when-needed` 또는 `when_needed`(영향 큼) | 밑줄 형식 별칭 허용 |

## 실행 예시

- 아래 예시는 구문 참고용이며 실행 결과는 환경마다 다름
- 예시의 ID(`sample-app-1a2b3c4d`)와 계획 ID(`plan-0123456789ab`)는 실제 `scan` · `update` 출력 값으로 바꾸어 실행함

```powershell
# 설치된 프로그램 전체 스캔 (네트워크 미호출)
appkeep scan --json

# GitHub 릴리스 및 winget 업그레이드 확인
appkeep check --json

# 특정 프로그램만 캐시 무시하고 재확인
appkeep check --id sample-app-1a2b3c4d --force --no-rescan --json

# 업데이트 있음 항목만 필터링 (전체 목록 미출력)
appkeep list --outdated --json

# 추적하지 않음(게임·출처 없는 항목) 필터링
appkeep list --untracked --json

# 출처 모름 묶음(게임·드라이버·시스템 구성 요소·숨김 제외, 서명 없음 우선 정렬) 필터링
appkeep list --unknown-origin --json

# 출처·업데이트 구분·검색어·개수 제한 필터링
appkeep list --source github --json
appkeep list --risk when-needed --json
appkeep list --source both --query overlay --limit 10 --json

# npm · uv 전역 도구 필터링
appkeep list --source npm --json
appkeep list --source uv --outdated --json

# 보안 정보가 있는 항목 필터링 (취약한 항목이 있으면 종료 코드 13)
appkeep list --security --json
appkeep list --security --outdated --json

# 상세 정보(버전, 업데이트 구분, 출처 근거, 소유자 변경, 릴리스 노트 원문) 조회
appkeep show sample-app-1a2b3c4d --json

# 한 줄 메모(200자 이하) 저장 · 삭제 (검색 --query에 포함)
appkeep note sample-app-1a2b3c4d "영상 편집용 보조 도구" --dry-run --json
appkeep note sample-app-1a2b3c4d --clear --json

# 출처 모름 묶음에서만 숨김 · 되돌리기 (기존 ignore와 분리)
appkeep origin-hide sample-app-1a2b3c4d --dry-run --json
appkeep origin-hide sample-app-1a2b3c4d --undo --json

# 무설치 프로그램 직접 등록 · 해제 (파일 미이동·미실행·미삭제, 중복 시 기존 항목 반환)
appkeep register "C:\Portable\SampleApp\SampleApp.exe" --name "SampleApp" --dry-run --json
appkeep register "C:\Portable\SampleApp" --repo owner/repo --json
appkeep unregister sample-app-1a2b3c4d --dry-run --json

# 업데이트 구분 직접 변경 · 자동 판정 복원
appkeep risk sample-app-1a2b3c4d when-needed --dry-run --json
appkeep risk sample-app-1a2b3c4d when-needed --json
appkeep risk sample-app-1a2b3c4d --reset --json

# 미연결 프로그램의 GitHub 저장소 후보 검색 (자동 연결 없음)
appkeep suggest sample-app-1a2b3c4d --json

# 검색 대상 미연결 프로그램 일괄 검색 (게임·드라이버·런타임·Windows 구성 요소 제외, 부분 저장·재개 지원)
appkeep suggest --all --json
appkeep suggest --all --limit 10 --no-wait --json

# 저장소 수동 연결 미리 보기(--dry-run) 및 실제 저장
appkeep link sample-app-1a2b3c4d owner/repo --dry-run --json
appkeep link sample-app-1a2b3c4d owner/repo --json

# 저장소 연결 해제(자동 연결 억제), 무시, 특정 버전 건너뛰기
appkeep unlink sample-app-1a2b3c4d --dry-run --json
appkeep ignore sample-app-1a2b3c4d --json
appkeep ignore sample-app-1a2b3c4d --undo --json
appkeep skip sample-app-1a2b3c4d 2.0.0 --json
appkeep skip sample-app-1a2b3c4d --clear --json

# 무설치(포터블) 탐색 폴더 조회·추가·제거
appkeep dirs list --json
appkeep dirs add "C:\Tools" --dry-run --json
appkeep dirs remove "C:\Tools" --dry-run --json

# 업데이트 계획 수립 (기본은 실행하지 않고 plan_id 발급, 전체 일괄 옵션 없음)
appkeep update sample-app-1a2b3c4d --json
appkeep update sample-app-1a2b3c4d --asset SampleApp-setup.exe --json

# 계획 ID 대조 후 실제 실행 (진행 상황은 stderr 한 줄 JSON)
appkeep update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json

# 선택 확인 게이트 옵션(필요한 경우에만 지정)
# --allow-unverified --allow-owner-change --allow-protected --allow-recent --allow-version-mismatch

# 직접 수정한 프로그램 보호 · 해제 · 무설치 백업 되돌리기 · 기록 조회
appkeep protect sample-app-1a2b3c4d --dry-run --json
appkeep protect sample-app-1a2b3c4d --json
appkeep rollback sample-app-1a2b3c4d --dry-run --json
appkeep rollback sample-app-1a2b3c4d --backup backup-0123456789ab --dry-run --json
appkeep history --id sample-app-1a2b3c4d --limit 20 --json
```

## 언어 선택

- 화면과 CLI는 한국어(`ko`) · 영어(`en`) · 일본어(`ja`)를 지원함
- 언어 결정 순서: `--lang` → 저장한 앱 설정(`config.json`의 `language`) → Windows 표시 언어(미지원 언어는 영어)
- 앱 설정의 `언어`에서 바꾸고 `저장`하면 바로 적용되며 CLI도 같은 설정을 따름
- CLI에서 한 번만 바꾸려면 `--lang`을 사용하며 저장된 설정보다 우선함
- `--lang`에 `ko`, `en`, `ja` 외의 값을 넣으면 종료 코드 `2`로 종료함
- 명령별 도움말에 언어를 지정할 때는 `appkeep --lang en help <명령>` 순서를 사용함(`appkeep help <명령> --lang en` 미지원)
- 저장소 소개, 릴리스 노트, 보안 공지 제목, winget 출력은 번역하지 않고 원문으로 표시함
- 옵션이나 값을 잘못 입력했을 때의 오류 문구와 사용법의 `[OPTIONS]`는 `--lang`과 관계없이 영어로 출력됨

```powershell
appkeep --lang en list --outdated
appkeep --lang ja --help
appkeep --lang en help update
```

## JSON 문장 필드와 코드 필드

- JSON의 문장 필드는 화면 언어나 `--lang`과 관계없이 항상 한국어임(기존 문장을 읽는 에이전트 호환 유지)
- 문장 필드 옆의 `<필드>_i18n`에 코드(`code`)와 값(`params`)이 있으며, 프로그램에서 판단할 때는 문장 대신 코드를 사용함
- `params`의 값이 다시 `code`와 `params`를 가진 객체일 수 있음
- 이전 버전이 저장한 자료에는 `_i18n` 필드가 없으며, 이때는 저장된 한국어 문장을 그대로 표시함
- `schema_version`은 `2.0`을 유지하고 아래 필드만 추가함

| 위치 | 추가 필드 |
|---|---|
| 프로그램 | `status_reason_i18n` · `disambiguator_i18n` · `modified_warning_i18n` |
| 업데이트 구분(`update_risk`) | `unclassified` · `reason_i18n` · `auto_reason_i18n` |
| 저장소 후보 | `match_reason_i18n` |
| 확인 정보(`check_meta`) | `error_i18n` |
| 목록 전체 | `winget_error_i18n` · `warnings_i18n`(배열) |
| 업데이트 계획 | `blocked_reason_i18n` · `asset_version_warning_i18n` · `installer_format_warning_i18n` · `owner_change_detail_i18n` · `checksum_asset_name_i18n` · `warning_i18n` · 배포 파일의 `reason_i18n`(배열) |
| 진행 · 결과 · 기록 | `message_i18n` · `reason_i18n` · `next_action_i18n` · `history_warnings_i18n`(배열) · `history_warning_i18n` |
| 오류 · `suggest` | `error_i18n` · `privacy_notice_i18n` |
| 설정(`config.json`) | `language`: `system`(기본값) · `ko` · `en` · `ja` |

- 아래 응답은 목록을 만들기 전의 빈 폴더에서 실제로 실행한 결과임

```powershell
appkeep show missing-00000000 --json
```

```json
{
  "schema_version": "2.0",
  "error": "잘못된 입력: 인벤토리가 없음. 먼저 scan 또는 check를 실행하세요",
  "error_i18n": {
    "code": "error_invalid_input",
    "params": { "detail": { "code": "cli_inventory_required" } }
  },
  "code": 1
}
```

## schema_version 이력

| 변경 | 추가 · 변경 내용 | 비고 |
|---|---|---|
| `1.0 → 1.1` | `untracked` 상태 값 · `summary.untracked` · 후보 메타(`owner`, `latest_release_date`, `strong_match`) | 신규 추가 |
| `1.1 → 1.2` | 일괄 검색 메타(`suggest_checked_at`, `suggest_eligible`, `disambiguator`, `latest_release_tag`, `publisher_matched`, `version_matched`, `summary.suggest_*`) | 신규 추가 |
| `1.2 → 2.0` | 자산 · 보호 · 보관함 메타(`release.assets`, `protected`, `modified_warning`, `download_archives`), 설정(`protected`, `show_download_archives`, `backup_max_*`) | 기존 1.x JSON 하위 호환 유지 |
| `2.0` 내 추가 필드 | 도구 정보(`package`), 보안 정보(`security`), 상태 사유 코드(`status_code`), 도구 목록 조회 실패(`tool_scan_errors`), `summary.known_exploited`, `summary.vulnerable`, `management` · `sources` · `origin.kind`의 `npm` · `uv` 값 | 버전 번호 · 기존 필드 의미 유지 · npm/uv 도구는 `status_reason` 빈 문자열, `status_code`로 사유 전달 |
| `2.0` 내 다국어 · 구분 추가 필드 | 문장 필드 옆 `<필드>_i18n`(코드 · 값), `update_risk.unclassified`, 설정 `language`(`system` · `ko` · `en` · `ja`) | 버전 번호 · 기존 한국어 문장 필드 유지 |

## 데이터 저장 위치

| 구분 | 기본 경로 | 테스트/격리 재정의 |
|---|---|---|
| 설정 (`config.json`) | `%APPDATA%\AppKeep` | `APPKEEP_DATA_DIR` |
| 인벤토리 (`inventory.json`) · 출처 기록 (`origin-records.json`) · 캐시 (`cache.json`) · 보안 자료와 npm/PyPI 조회 결과 (`security-cache.json`) · 무설치 버전 기록 (`portable-versions.json`) · 아이콘 (`icons/`) · 계획 (`plans/`) · 백업 (`backups/`) · 임시 다운로드 (`downloads/`) · 기록 (`history.json`) | `%LOCALAPPDATA%\AppKeep` | `APPKEEP_DATA_DIR` |

- GitHub 토큰은 실행할 때 `gh auth token`으로 받아 메모리에서만 사용하며 위 파일과 로그에 남기지 않음
- `gh` CLI가 없거나 로그인되지 않은 상태에서도 비인증 모드로 동작함
