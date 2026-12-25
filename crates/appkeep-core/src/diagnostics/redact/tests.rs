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
        (r"\\?\C:\Tools", r"\\?\C:\Tools"),
    ]);
}
