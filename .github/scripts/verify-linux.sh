#!/usr/bin/env bash
# @file verify-linux.sh
# @brief 빌드한 CLI와 데스크톱 앱을 실제로 실행해 구조, 종료 코드, 세 언어, 배포 파일 선택, 설치와 삭제, 창 표시를 확인한다.
#
# 사용법: verify-linux.sh <x64|arm64> <cli|app> <target/release 폴더> <결과 폴더>
# 자료는 임시 폴더(PATCHCRAB_DATA_DIR)에만 저장한다. app은 deb를 설치했다가 지우므로 sudo가 필요하고, 창은 가상 화면에만 띄운다.
set -uo pipefail

arch=$1 part=$2 bin=$(realpath "$3")
mkdir -p "$4"
out=$(realpath "$4")
work=$(mktemp -d)
failed=0
: > "$out/result-$part.txt"

say() { echo "$*" | tee -a "$out/result-$part.txt"; }
# check <이름> <설명> <명령...>: 명령이 성공하면 PASS. 명령의 출력은 버린다.
check() {
  local name=$1 detail=$2
  shift 2
  if "$@" > /dev/null; then say "PASS $name | $detail"; else say "FAIL $name | $detail"; failed=1; fi
}
elf_ok() { readelf -h "$1" | grep -q "Machine:.*$machine"; }
glibc() { readelf -V "$1" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1; }
user_data() { find "$HOME/.local/share/patchcrab" "$HOME/.config/patchcrab" "$HOME/.cache/patchcrab" "$HOME/.local/share/PatchCrab" -type f -printf '%p %s %T@\n' 2>/dev/null; }

machine=$([ "$arch" = arm64 ] && echo AArch64 || echo X86-64)
before=$(user_data)

verify_cli() {
  local cli=$bin/pcrab data=$work/data assets=$work/asset-data code
  ak() { PATCHCRAB_DATA_DIR=$1 "$cli" "${@:2}"; }
  check "elf pcrab" "$machine, $(stat -c %s "$cli") bytes, needs $(glibc "$cli")" elf_ok "$cli"

  # 1. 이 PC의 설치 목록 검색과 확인. GitHub 요청 한도에 따라 20이 나올 수 있어 값을 기록한다.
  ak "$data" scan --json > "$out/scan.json" 2> "$out/scan.stderr.txt"; code=$?
  check scan "exit $code, $(jq -c '[.apps[].sources[]] | group_by(.) | map({(.[0]): length}) | add' "$out/scan.json")" \
    jq -e --argjson c $code '.schema_version == "2.0" and ($c == 0 or $c == 20)' "$out/scan.json"
  ak "$data" check --no-rescan --json > "$out/check.json" 2> "$out/check.stderr.txt"; code=$?
  check check "exit $code" jq -e --argjson c $code '.schema_version == "2.0" and ([0, 10, 20] | index($c) != null)' "$out/check.json"
  ak "$data" list --json > "$out/list.json"; code=$?
  check list "exit $code, $(jq -c .summary "$out/list.json")" jq -e --argjson c $code '$c == 0 and .summary.total > 0' "$out/list.json"
  ak "$data" show no-such-app-00000000 --json > /dev/null 2>&1; code=$?
  check "exit-code unknown id" "exit $code, expected 3" [ $code -eq 3 ]
  ak "$data" list --no-such-option > /dev/null 2>&1; code=$?
  check "exit-code bad option" "exit $code, expected 2" [ $code -eq 2 ]

  # 2. 설치 파일을 받지 않고 실제 릴리스의 파일 이름으로 선택 규칙을 확인한다.
  local cpu sample name exe version repo dir id chosen expected
  cpu=$([ "$arch" = arm64 ] && echo 'aarch64|arm64' || echo 'x86_64|amd64')
  for sample in ripgrep:rg:13.0.0:BurntSushi/ripgrep delta:delta:0.15.0:dandavison/delta; do
    IFS=: read -r name exe version repo <<< "$sample"
    dir=$work/apps/$name-$version
    mkdir -p "$dir"
    cp /bin/true "$dir/$exe"
    id=$(ak "$assets" register "$dir" --name "$name" --repo "$repo" --json | jq -r .app.id)
    ak "$assets" check --id "$id" --no-rescan --json > /dev/null 2> "$work/check.err"; code=$?
    ak "$assets" update "$id" --json > "$out/plan-$name.json" 2>&1
    if [ $code -ne 10 ]; then
      # 요청 한도처럼 규칙과 관계없는 이유로 릴리스를 읽지 못한 경우이다.
      say "SKIP asset $name | check exit $code: $(tail -1 "$work/check.err")"
      continue
    fi
    chosen=$(jq -r '.items[0].selected_asset.name' "$out/plan-$name.json")
    check "asset $name" "selected '$chosen'" grep -qE "($cpu).*linux" <<< "$chosen"
  done
  ak "$assets" list --outdated --json > "$work/outdated.json"; code=$?
  expected=$(jq 'if .summary.outdated > 0 then 10 else 0 end' "$work/outdated.json")
  check "exit-code list --outdated" "exit $code, expected $expected" [ "$code" = "$expected" ]

  # 3. 세 언어. 프로그램 이름에 섞인 글자에 영향을 받지 않도록 견본 두 개만 있는 목록과 도움말로 확인한다.
  # `\p{Hangul}`은 여러 문자가 함께 쓰는 문장 부호에도 맞아 글자의 범위를 직접 적는다.
  local lang hangul='[\x{AC00}-\x{D7A3}]' kana='[\x{3041}-\x{3096}\x{30A1}-\x{30FA}]' text
  has() { LC_ALL=C.UTF-8 grep -qP "$1" "$text"; }
  for lang in ko en ja; do
    text=$out/text-$lang.txt
    { ak "$assets" --lang $lang list; ak "$assets" --lang $lang --help; } > "$text"
    case $lang in
      ko) has "$hangul" && ! has "$kana" ;;
      en) ! has "$hangul" && ! has "$kana" ;;
      ja) has "$kana" && ! has "$hangul" ;;
    esac
    code=$?
    check "language $lang" "$(head -1 "$text")" [ $code -eq 0 ]
  done
}

# 가상 화면에 앱을 띄워 창과 화면 내용을 확인한다.
show_window() {
  local name=$1 colors=0 window app
  shift
  PATCHCRAB_DATA_DIR=$work/window-$name "$@" > "$out/$name.log" 2>&1 &
  app=$!
  for _ in $(seq 60); do
    window=$(xdotool search --onlyvisible --name '^PatchCrab$' 2> /dev/null | head -1)
    [ -n "$window" ] && break
    sleep 1
  done
  # WebKitGTK가 첫 화면을 그릴 때까지 기다린다. 빈 화면이나 오류 화면은 색이 몇 개뿐이다.
  for _ in $(seq 20); do
    sleep 1
    import -window root "$out/$name.png" 2> /dev/null && colors=$(identify -format %k "$out/$name.png")
    [ "$colors" -gt 50 ] && break
  done
  check "window $name" "window '$window', $colors colors" [ -n "$window" -a "$colors" -gt 50 ]
  kill $app 2> /dev/null
  wait $app 2> /dev/null
}

verify_app() {
  local deb image package files exe desktop icon
  check "elf patchcrab-desktop" "$machine, $(stat -c %s "$bin/patchcrab-desktop") bytes, needs $(glibc "$bin/patchcrab-desktop")" elf_ok "$bin/patchcrab-desktop"
  deb=$(ls "$bin"/bundle/deb/*.deb)
  image=$(ls "$bin"/bundle/appimage/*.AppImage)
  package=$(dpkg-deb -f "$deb" Package)
  say "INFO deb | $(basename "$deb"), $(dpkg-deb -f "$deb" Package Version Architecture Depends Recommends | paste -sd';')"

  # 1. deb 설치. 의존 패키지까지 저장소에서 설치된다.
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y "$deb" > "$out/deb-install.log" 2>&1
  check "deb install" "$(dpkg-query -W -f '${Status} ${Version}' "$package" 2>&1)" dpkg-query -W "$package"
  files=$(dpkg-query -L "$package")
  exe=/usr/bin/patchcrab-desktop
  desktop=$(grep '\.desktop$' <<< "$files")
  icon=$(sed -n 's/^Icon=//p' "$desktop")
  check "deb libraries" "$exe" bash -c '! ldd "$1" | grep "not found"' _ "$exe"
  check "deb desktop file" "$desktop: $(grep -E '^(Name|Exec|Icon|Categories)=' "$desktop" | paste -sd' ')" desktop-file-validate "$desktop"
  # 공식 릴리스에는 개발 빌드 표시가 붙으면 안 된다.
  check "deb command" "$(/usr/bin/pcrab --version 2>&1)" bash -c 'shown=$(/usr/bin/pcrab --version) && { [ "$PATCHCRAB_OFFICIAL_RELEASE" != 1 ] || ! grep -q dev <<< "$shown"; }'
  check "deb licenses" "$(grep -c '/licenses/' <<< "$files") files" grep -q '/licenses/THIRD-PARTY.txt$' <<< "$files"
  check "deb icons" "$(grep "/$icon.png" <<< "$files" | paste -sd' ')" grep -q "/hicolor/128x128/apps/$icon.png" <<< "$files"

  # 2. 창 표시
  Xvfb :97 -screen 0 1280x860x24 > /dev/null 2>&1 &
  local screen=$!
  export DISPLAY=:97 GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
  unset WAYLAND_DISPLAY
  sleep 2
  show_window deb "$exe"
  # 실행기에 FUSE가 없어도 풀어서 실행한다.
  APPIMAGE_EXTRACT_AND_RUN=1 show_window appimage "$image"
  kill $screen

  # 3. 삭제
  sudo DEBIAN_FRONTEND=noninteractive apt-get remove -y "$package" > "$out/deb-remove.log" 2>&1
  check "deb remove" "$exe" [ ! -e "$exe" -a ! -e "$desktop" ]
}

"verify_$part"
check "user data untouched" "patchcrab folders in the home directory" [ "$(user_data)" = "$before" ]
rm -rf "$work"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  { echo '```'; cat "$out/result-$part.txt"; echo '```'; } >> "$GITHUB_STEP_SUMMARY"
fi
exit $failed
