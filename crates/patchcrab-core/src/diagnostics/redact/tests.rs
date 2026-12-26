//! @file tests.rs
//! @brief 가리기 시험. 이름과 비밀 값은 모두 지어낸 것이다.

use super::*;

fn sample() -> Redactor {
    Redactor::with_names([("Administrator", "<user>"), ("홍길동", "<user>"), ("DESK-77", "<computer>"), ("CORP", "<domain>")])
        .allow_repos(["Acme/Tool".to_string()])
}

fn check(cases: &[(&str, &str)]) {
    for (before, after) in cases {
        let result = sample().apply(before);
        assert_eq!(result.text, *after, "{before}");
        assert_eq!(result.count > 0, before != after, "{before}");
        // 로그를 쓸 때와 진단 파일을 만들 때 두 번 거쳐도 달라지지 않는다.
        assert_eq!(sample().apply(after), Redacted { text: after.to_string(), count: 0 }, "{before}");
    }
}

#[test]
fn hides_user_folders_in_every_spelling() {
    check(&[
        (r"C:\Users\Someone Else\AppData\x.log", r"C:\Users\<user>\AppData\x.log"),
        (r"d:/users/me/Downloads", r"d:/users/<user>/Downloads"),
        (r#"{"path":"C:\\Users\\kim\\a.exe"}"#, r#"{"path":"C:\\Users\\<user>\\a.exe"}"#),
        (r"C:\Users\ADMINI~1\AppData\Local\Temp", r"C:\Users\<user>\AppData\Local\Temp"),
        (r#""C:\\Users\\\ud64d\uae38\ub3d9\\x""#, r#""C:\\Users\\\<user>\\x""#),
        ("file:///C:/Users/kim/a.txt", "file:///C:/Users/<user>/a.txt"),
        ("C%3A%5CUsers%5C%ED%99%8D%5CAppData", "C%3A%5CUsers%5C<user>%5CAppData"),
        (r"C:\Users\Public\Desktop", r"C:\Users\Public\Desktop"),
        (r"C:\Program Files\Tool", r"C:\Program Files\Tool"),
    ]);
}

/// 같은 이름이 구분자 하나를 두고 이어져도 모두 가린다.
#[test]
fn hides_a_name_that_repeats_right_after_itself() {
    let redactor = Redactor::with_names([("john", "<user>"), ("User", "<user>"), ("Computer", "<computer>")]);
    for (before, after) in [
        (r"C:\Program Files\john\john\app.exe", r"C:\Program Files\<user>\<user>\app.exe"),
        ("john john,john", "<user> <user>,<user>"),
        // 가린 자리의 글자와 이름이 같아도 다시 가리지 않는다.
        (r"C:\Users\User\AppData", r"C:\Users\<user>\AppData"),
        ("scope user on this computer", "scope user on this computer"),
    ] {
        let once = redactor.apply(before).text;
        assert_eq!(once, after);
        assert_eq!(redactor.apply(&once).text, after);
    }
}

/// 두 글자 이름은 흔하지만 다른 낱말에도 섞여 있으므로 따로 떨어져 있을 때만 가린다.
#[test]
fn hides_short_names_only_when_they_stand_alone() {
    let korean = Redactor::with_names([("민수", "<user>"), ("go", "<user>"), ("C", "<user>")]);
    for (before, after) in [
        (r"DESK\민수", r"DESK\<user>"),
        (r#"{"p":"C:\\Program Files\\민수\\a.exe"}"#, r#"{"p":"C:\\Program Files\\<user>\\a.exe"}"#),
        ("소유자 민수, '민수' (민수)", "소유자 <user>, '<user>' (<user>)"),
        ("민수의 PC와 국민수첩", "민수의 PC와 국민수첩"),
        (r"\ubbfc\uc218 \uad6d\ubbfc\uc218\ucca9", r"<user> \uad6d\ubbfc\uc218\ucca9"),
        (r"DESK\go go google", r"DESK\<user> <user> google"),
        // 패키지 ID · 버전 · 옵션 · 드라이브는 원인을 찾는 데 필요하다.
        ("--id Acme.go --go=1 v1.go-2 go.exe", "--id Acme.go --go=1 v1.go-2 go.exe"),
        (r"C:\Program Files\Tool", r"C:\Program Files\Tool"),
    ] {
        let once = korean.apply(before).text;
        assert_eq!(once, after);
        assert_eq!(korean.apply(&once).text, after);
    }
}

#[test]
fn hides_every_spelling_of_a_network_share() {
    check(&[
        (r"path:\\files\team\setup.exe", r"path:\\<server>\<share>\setup.exe"),
        (r"\\?\UNC\files\team\setup.exe", r"\\?\UNC\<server>\<share>\setup.exe"),
        (r#""\\\\?\\UNC\\files\\team\\a.exe""#, r#""\\\\?\\UNC\\<server>\\<share>\\a.exe""#),
        ("file://files.company.com/team/a.exe", "file://<server>/<share>/a.exe"),
        ("file:////files/team/a.exe", "file:////<server>/<share>/a.exe"),
        (r"https:\/\/example.com\/a", r"https:\/\/example.com\/a"),
        (r"\\?\C:\Program Files\Tool", r"\\?\C:\Program Files\Tool"),
        (r#"{"p":"C:\\Windows\\System32\\a.dll"}"#, r#"{"p":"C:\\Windows\\System32\\a.dll"}"#),
    ]);
}

/// 사람이나 회사의 이름이 들어 있을 수 있는 폴더는 깊이만 남긴다.
#[test]
fn hides_folder_names_outside_the_standard_places() {
    check(&[
        (r"D:\김철수_개인\Tools\app.exe", r"D:\<folder>\<folder>\app.exe"),
        (r#"{"p":"D:\\김철수 개인\\my app.exe"}"#, r#"{"p":"D:\\<folder>\\my app.exe"}"#),
        (r"D:\OneDrive - 회사명\a\setup.exe /quiet", r"D:\<folder>\<folder>\setup.exe /quiet"),
        (r"C:\Users\kim\OneDrive - 회사명\문서\a.txt", r"C:\Users\<user>\OneDrive - <folder>\문서\a.txt"),
        ("d:/work/회사/a.log and E:/x/b.log", "d:/<folder>/<folder>/a.log and E:/<folder>/b.log"),
        (r"\\files\team\김철수\setup.exe", r"\\<server>\<share>\<folder>\setup.exe"),
        // 구분자가 섞여 있어도 끝까지 가리고, 빈칸 뒤의 `/`는 옵션으로 본다.
        (r"D:\김철수/회사/app.exe", r"D:\<folder>/<folder>/app.exe"),
        (r"D:/김철수\회사\app.exe /quiet", r"D:/<folder>\<folder>\app.exe /quiet"),
        (r#"{"p":"D:\\김철수/회사\\app.exe"}"#, r#"{"p":"D:\\<folder>/<folder>\\app.exe"}"#),
        (r"D:\회사 /quiet", r"D:\<folder> /quiet"),
        ("file:///D:/회사/a.txt", "file:///D:/<folder>/a.txt"),
        // 경로만 든 값은 마지막 폴더까지 가린다.
        (r"D:\김철수_개인\Tools", r"D:\<folder>\<folder>"),
        (r"D:\김철수 개인\", r"D:\<folder>\"),
        (r"D:\app.exe", r"D:\app.exe"),
        (r"D:\", r"D:\"),
        // 표준 폴더와 원인을 찾는 데 필요한 값은 남긴다.
        (r"C:\Program Files (x86)\Acme\Tool\a.exe", r"C:\Program Files (x86)\Acme\Tool\a.exe"),
        (r"C:\ProgramData\Acme\x", r"C:\ProgramData\Acme\x"),
        (r"C:\Windows\Installer\b06c6d.msi", r"C:\Windows\Installer\b06c6d.msi"),
        (r"ARP\Machine\X64\{23A3C2D3} 7.6.11.0 0x8A150006 Acme.Tool", r"ARP\Machine\X64\{23A3C2D3} 7.6.11.0 0x8A150006 Acme.Tool"),
        (r"HKLM:\SOFTWARE\Acme\Tool", r"HKLM:\SOFTWARE\Acme\Tool"),
    ]);
}

#[test]
fn hides_names_outside_paths() {
    check(&[
        ("run as DESK-77\\Administrator now", "run as <computer>\\<user> now"),
        ("홍길동의 PC", "<user>의 PC"),
        ("name=%ED%99%8D%EA%B8%B8%EB%8F%99;", "name=<user>;"),
        (r"\ud64d\uae38\ub3d9", "<user>"),
        ("temp ADMINI~1 file", "temp <user> file"),
        ("CORP and corporate", "<domain> and corporate"),
        ("owner S-1-5-21-111-222-333-1001 ok", "owner <sid> ok"),
        ("mail someone@example.com, tool@2.0.0", "mail <email>, tool@2.0.0"),
    ]);
}

#[test]
fn hides_secrets_but_keeps_what_explains_the_failure() {
    let token = format!("{}{}", "ghp_", "a1B2c3D4e5F6g7H8i9J0");
    check(&[
        (&format!("using {token} now"), "using <redacted> now"),
        ("Authorization: Bearer abc.def.ghi", "Authorization: <redacted>"),
        (r#"{"Proxy-Authorization":"Basic QWxhZGRpbjpvcGVu"}"#, r#"{"Proxy-Authorization":"<redacted>"}"#),
        ("Cookie: a=1; b=2", "Cookie: <redacted>"),
        ("sent bearer abcdefgh12345", "sent bearer <redacted>"),
        ("GITHUB_TOKEN=abc123 next", "GITHUB_TOKEN=<redacted> next"),
        (r#""client_secret": "s3cr3t""#, r#""client_secret": "<redacted>""#),
        ("setup.exe --license-key ABCD-1234 /quiet", "setup.exe --license-key <redacted> /quiet"),
        ("/password hunter2", "/password <redacted>"),
        // 비밀이 아닌 말은 남긴다.
        (r"registry key: ARP\Machine\X64\Tool", r"registry key: ARP\Machine\X64\Tool"),
        ("the token was rejected", "the token was rejected"),
        ("exit code 0x8A150006, signature valid", "exit code 0x8A150006, signature valid"),
        ("winget upgrade --id Acme.Tool --exact --scope machine", "winget upgrade --id Acme.Tool --exact --scope machine"),
    ]);
}

#[test]
fn trims_addresses_and_hides_unconfirmed_repositories() {
    check(&[
        ("https://user:pw@cdn.example.com/a/b.exe?sig=1#x", "https://cdn.example.com/a/b.exe"),
        ("https://github.com/Acme/Tool/releases/v1", "https://github.com/Acme/Tool/releases/v1"),
        ("https://github.com/acme/hidden/releases/v1", "https://github.com/<repo>/releases/v1"),
        ("https://api.github.com/repos/acme/hidden", "https://api.github.com/repos/<repo>"),
        ("http://npm.corp:4873/pkg", "http://<internal>"),
        ("http://10.0.0.5/x and http://127.0.0.1:80/", "http://<internal> and http://<internal>"),
        (r"\\files\team\setup.exe", r"\\<server>\<share>\setup.exe"),
        (r#"{"p":"\\\\files\\team\\setup.exe"}"#, r#"{"p":"\\\\<server>\\<share>\\setup.exe"}"#),
    ]);
}

/// 이름이 흔한 낱말이어도 필드 이름과 코드, ID는 남기고, 경로와 문장에서는 가린다.
#[test]
fn hides_values_but_keeps_field_names_and_codes() {
    let redactor = Redactor::with_names([("admin", "<user>"), ("MSI", "<computer>"), ("app", "<user>"), ("winget", "<user>")]);
    let before = serde_json::json!({
        "running_as_admin": true, "app_id": "msi-app-1a2b", "installer_kind": "msi", "method": "winget", "version_after": "1.0-app",
        "name": "MSI Center", "winget": { "package_id": "MSI.Center", "source": "winget" }, "arp_id": r"ARP\Machine\X64\MSI",
        "reason": { "code": "app_failed", "params": { "name": "MSI Center", "detail": r"admin@MSI: D:\admin\x.msi", "path": r"C:\Tools\admin\setup.msi" } },
        "args": ["--id", "MSI.Center", "--app", "--scope", "machine", r"C:\Program Files\admin\a.exe", "admin"],
        "artifact_name": "MSI.Center", "file": "app-admin-2.0.exe", "program": r"C:\Program Files\admin\MSI.exe",
        "install_location": r"D:\회사\MSI", "client_secret": "s3cr3t", "url": "https://example.com/a?token=x",
    });
    let mut value = before.clone();
    redactor.apply_json(&mut value);
    let mut expected = before;
    expected["reason"]["params"]["detail"] = r"<user>@<computer>: D:\<user>\x.msi".into();
    expected["reason"]["params"]["path"] = r"C:\<folder>\<user>\setup.msi".into();
    expected["args"][5] = r"C:\Program Files\<user>\a.exe".into();
    expected["args"][6] = "<user>".into();
    expected["program"] = r"C:\Program Files\<user>\<computer>.exe".into();
    expected["install_location"] = r"D:\<folder>\<computer>".into();
    expected["client_secret"] = "<redacted>".into();
    expected["url"] = "https://example.com/a".into();
    assert_eq!(value, expected);
    // 로그를 쓸 때와 진단 파일을 만들 때 두 번 거친다.
    redactor.apply_json(&mut value);
    assert_eq!(value, expected);

    let line = "'--id' 'MSI.Center' by admin; App id: MSI.Center App name: MSI Center";
    let hidden = "'--id' 'MSI.Center' by <user>; App id: MSI.Center App name: MSI Center";
    assert_eq!(redactor.apply(line).text, hidden);
    assert_eq!(redactor.apply(hidden).text, hidden);
}

#[cfg(not(windows))]
#[test]
fn hides_people_and_disks_in_linux_paths() {
    check(&[
        ("/home/kim/.local/share/patchcrab/logs", "/home/<user>/.local/share/patchcrab/logs"),
        ("cannot open '/home/kim': denied", "cannot open '/home/<user>': denied"),
        ("PATH=/usr/bin:/home/kim/bin:/opt/Tool/bin", "PATH=/usr/bin:/home/<user>/bin:/opt/Tool/bin"),
        ("file:///home/kim/a.txt", "file:///home/<user>/a.txt"),
        ("%2Fhome%2Fkim%2Fa.txt", "%2Fhome%2F<user>%2Fa.txt"),
        ("/run/user/1000/bus", "/run/user/<uid>/bus"),
        ("file:///run/user/1000/doc/a.txt", "file:///run/user/<uid>/doc/a.txt"),
        ("%2Frun%2Fuser%2F1000%2Fbus", "%2Frun%2Fuser%2F<uid>%2Fbus"),
        // 홈 폴더 아래의 폴더 이름에는 회사나 작업의 이름이 들어 있을 수 있다.
        ("/home/kim/Acme/tools/sample.AppImage", "/home/<user>/<folder>/<folder>/sample.AppImage"),
        ("open /home/kim/Acme failed", "open /home/<user>/<folder> failed"),
        ("/home/kim/Applications/Sample/run", "/home/<user>/Applications/Sample/run"),
        ("/home/kim/snap/sample/12/a.log", "/home/<user>/snap/sample/12/a.log"),
        ("/root/acme/tool/x.sh and /root/.cache/a", "/root/<folder>/<folder>/x.sh and /root/.cache/a"),
        ("/run/systemd/system/x.service", "/run/systemd/system/x.service"),
        ("/media/kim/Acme Backup/tools/app.AppImage", "/media/<user>/<folder>/<folder>/app.AppImage"),
        ("/run/media/kim/DISK/a.zip", "/run/media/<user>/<folder>/a.zip"),
        ("/mnt/acme/tools/sample", "/mnt/<folder>/<folder>/<folder>"),
        ("/data/acme/a.tar.gz 다음 /srv/acme/b.deb", "/<folder>/<folder>/a.tar.gz 다음 /srv/<folder>/b.deb"),
        ("홍길동@DESK-77:~$", "<user>@<computer>:~$"),
        // 경로가 아닌 것
        ("https://example.com/home/page/x", "https://example.com/home/page/x"),
        ("setup.exe /quiet /norestart owner/repo", "setup.exe /quiet /norestart owner/repo"),
        ("https://github.com/acme/tool/releases", "https://github.com/acme/tool/releases"),
        ("error processing /var/cache/apt/archives/x_1.0_amd64.deb (--unpack)", "error processing /var/cache/apt/archives/x_1.0_amd64.deb (--unpack)"),
    ]);
    assert_eq!(sample().apply_folder("/mnt/Acme Corp").text, "/mnt/<folder>");
    assert_eq!(sample().apply_folder("/home/kim").text, "/home/<user>");
    assert_eq!(sample().apply_folder("/opt/Tool").text, "/opt/Tool");
}

#[cfg(not(windows))]
#[test]
fn hides_computer_names_except_the_ones_distributions_choose() {
    let names = |host: &str| super::host_names(host).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert_eq!(names("desk-77.example.test"), ["desk-77.example.test", "desk-77"]);
    for common in ["localhost", "ubuntu", "Debian", "linux"] {
        assert!(names(common).is_empty(), "{common}");
    }
    let redactor = Redactor::with_names(super::host_names("desk-77"));
    assert_eq!(redactor.apply("on desk-77 now").text, "on <computer> now");
}
