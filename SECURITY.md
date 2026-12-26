# 보안 제보 / Security policy

## 한국어

PatchCrab의 취약점은 이슈로 올리지 말고 비공개로 알려 주세요.

1. 저장소의 [Security 탭에서 `Report a vulnerability`](https://github.com/ForUltraplayer/PatchCrab/security/advisories/new)를 누릅니다. GitHub 로그인이 필요하며, 내용은 관리자만 볼 수 있습니다.
2. PatchCrab 버전, 운영체제, 다시 일어나게 하는 순서, 예상되는 피해를 적어 주세요. 진단 파일을 붙일 때는 먼저 열어서 개인 정보가 없는지 확인하세요.
3. 확인한 뒤 고친 버전과 공지를 함께 냅니다. 개인이 운영하는 프로젝트라 답변 시한을 약속하지는 못합니다.

| 알려 주세요 | 여기서 다루지 않습니다 |
|---|---|
| 확인하지 않은 파일이나 명령이 실행되는 경우 | PatchCrab이 업데이트하는 다른 프로그램의 취약점. 그 프로그램의 제작자에게 알려 주세요. |
| 해시나 서명 검증을 건너뛰게 만드는 방법 | 제작자가 올린 릴리스 자체에 악성 코드가 든 경우. PatchCrab은 이를 가려내지 못합니다. |
| 관리자 권한으로 실행할 때 다른 프로그램이 끼어드는 방법 | 코드 서명이 없어 나오는 SmartScreen 경고 |
| 토큰, 사용자 이름, 경로가 로그나 외부로 나가는 경우 | |

보안 수정은 가장 최근 버전에만 넣습니다.

## English

Please report vulnerabilities in PatchCrab privately, not as an issue.

1. Click [`Report a vulnerability` in the Security tab](https://github.com/ForUltraplayer/PatchCrab/security/advisories/new). You need to be signed in to GitHub, and only the maintainer can read the report.
2. Include the PatchCrab version, your operating system, the steps to reproduce the problem, and what harm it could do. Open a diagnostics file and check it for personal information before you attach it.
3. Once confirmed, a fixed version and an advisory are published together. This is a personal project, so there is no promised response time.

| Please report | Not covered here |
|---|---|
| A file or command runs without being confirmed | Vulnerabilities in the apps PatchCrab updates. Report them to the maker of that app. |
| A way to skip hash or signature checks | Malicious code in a release published by the maker. PatchCrab can't detect that. |
| A way for another program to interfere while running as administrator | SmartScreen warnings caused by the missing code signature |
| Tokens, user names, or paths that end up in logs or leave the PC | |

Only the latest version gets security fixes.
