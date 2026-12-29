//! @file help.rs
//! @brief 표시 언어 결정과 명령 도움말 문구 주입 (문구는 `locales/*/cli.json`의 `help.*`)

use patchcrab_core::model::LanguageSetting;
use patchcrab_i18n::{Lang, has, tr};
use clap::Command;

const EXAMPLES: &[&str] = &[
    "scan --json",
    "check --json",
    "check --id sample-app-1a2b3c4d --force --json",
    "list --outdated --json",
    "list --untracked --json",
    "list --unknown-origin --json",
    "list --risk when-needed --json",
    "list --risk unknown --outdated --json",
    "list --received --json",
    "list --source github --json",
    "list --source both --query overlay --json",
    "list --source npm --json",
    "list --source uv --outdated --json",
    "list --security --json",
    "list --security --outdated --lang en",
    "show sample-app-1a2b3c4d --json",
    "note sample-app-1a2b3c4d \"{note}\" --dry-run --json",
    "note sample-app-1a2b3c4d --clear --json",
    "origin-hide sample-app-1a2b3c4d --dry-run --json",
    "origin-hide sample-app-1a2b3c4d --undo --json",
    "register C:\\Portable\\SampleApp\\SampleApp.exe --dry-run --json",
    "register C:\\Portable\\SampleApp --repo owner/repo --json",
    "unregister sample-app-1a2b3c4d --dry-run --json",
    "risk sample-app-1a2b3c4d when-needed --dry-run --json",
    "risk sample-app-1a2b3c4d --reset --json",
    "suggest sample-app-1a2b3c4d --json",
    "suggest --all --json",
    "suggest --all --limit 10 --no-wait --json",
    "suggest sample-app-1a2b3c4d --winget --json",
    "link sample-app-1a2b3c4d owner/repo --dry-run --json",
    "link sample-app-1a2b3c4d owner/repo --package @scope/name --json",
    "link sample-app-1a2b3c4d --winget Publisher.SampleApp --dry-run --json",
    "unlink sample-app-1a2b3c4d --winget --json",
    "received-show sample-app-1a2b3c4d --dry-run --json",
    "skip sample-app-1a2b3c4d 2.0.0 --dry-run --json",
    "ignore sample-app-1a2b3c4d --json",
    "pin sample-app-1a2b3c4d --reason \"{note}\" --json",
    "pin sample-app-1a2b3c4d --undo --json",
    "discover --feed popular --json",
    "discover --category developer --platform linux --query editor --json",
    "releases owner/repo --json",
    "releases sample-app-1a2b3c4d --prerelease --json",
    "inspect https://github.com/owner/repo --json",
    "install owner/repo --json",
    "install owner/repo --tag v1.2.0 --pin --json",
    "install owner/repo --plan install-20260101000000000-1234 --yes --json",
    "setup-log sample-app-1a2b3c4d \"Theme set to dark\" --kind config --json",
    "update sample-app-1a2b3c4d --json",
    "update sample-app-1a2b3c4d --to v1.2.0 --json",
    "update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json",
    "self-update --json",
    "self-update --plan self-20260101000000000-1234 --yes --json",
    "background --json",
    "background on --interval-hours 24 --json",
    "background off --json",
    "protect sample-app-1a2b3c4d --dry-run --json",
    "rollback sample-app-1a2b3c4d --dry-run --json",
    "backups --json",
    "backups remove bk-20260101000000-123 --yes --json",
    "uninstall sample-app-1a2b3c4d --json",
    "uninstall sample-app-1a2b3c4d --plan uninstall-20260101000000-0123456789ab --yes --json",
    "history --limit 20 --json",
    "diagnose sample-app-1a2b3c4d --json",
    "diagnose sample-app-1a2b3c4d --out C:\\Temp\\pcrab.zip",
    "dirs add C:\\Tools --dry-run --json",
];
const EXIT_CODES: &[u8] = &[0, 1, 2, 3, 10, 11, 12, 13, 20];
const NOTES: &[&str] = &[
    "stdout", "language", "untrusted", "dry_run", "install", "uninstall", "security", "tools", "sent_data", "both", "token",
];

/// 도움말은 인자 해석 중에 출력되므로 `--lang`을 먼저 찾는다. 잘못된 값은 뒤의 인자 해석이 거부한다.
pub fn requested_language(args: &[String]) -> Option<LanguageSetting> {
    let value = args.iter().take_while(|a| *a != "--").enumerate().find_map(|(i, a)| {
        a.strip_prefix("--lang=")
            .or_else(|| (a == "--lang").then(|| args.get(i + 1).map(String::as_str)).flatten())
    })?;
    match serde_json::from_value(value.into()) {
        Ok(LanguageSetting::System) | Err(_) => None,
        Ok(setting) => Some(setting),
    }
}

fn first_key(lang: Lang, keys: [String; 2]) -> String {
    let [specific, common] = keys;
    if has(lang, &specific) { specific } else { common }
}

fn describe(cmd: Command, lang: Lang, path: &str) -> Command {
    // `pcrab help dirs add`처럼 자동으로 만들어지는 도움말 명령은 원래 명령의 문구를 쓴다.
    let segments = path.split('.').filter(|s| !s.is_empty() && *s != "help").collect::<Vec<_>>();
    let own = segments.join(".");
    let about = if path.is_empty() {
        "help.about".to_string()
    } else if own.is_empty() || path.ends_with(".help") {
        "help.help".to_string()
    } else {
        format!("help.{own}")
    };
    let template = format!(
        "{{about-with-newline}}\n{} {{usage}}\n\n{{all-args}}{{after-help}}",
        tr!(lang, "help.heading.usage")
    );
    cmd.about(tr!(lang, &about))
        .help_template(template)
        .subcommand_help_heading(tr!(lang, "help.heading.commands"))
        .mut_args(|arg| {
            let id = arg.get_id().to_string();
            let key = first_key(lang, [format!("help.{own}.{id}"), format!("help.arg.{id}")]);
            let heading = if arg.is_positional() { "help.heading.arguments" } else { "help.heading.options" };
            let values = arg
                .get_possible_values()
                .iter()
                .map(|v| v.get_name().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let help = if values.is_empty() || !arg.get_action().takes_values() {
                tr!(lang, &key)
            } else {
                format!("{} [{}]", tr!(lang, &key), tr!(lang, "help.values", values = values))
            };
            arg.help(help).help_heading(tr!(lang, heading)).hide_possible_values(true)
        })
        .mut_subcommands(|sub| {
            let child = if path.is_empty() {
                sub.get_name().to_string()
            } else {
                format!("{path}.{}", sub.get_name())
            };
            describe(sub, lang, &child)
        })
}

/// Linux에서는 winget 예시를 빼고 경로를 Linux 형식으로 바꾼다.
fn examples(windows: bool) -> impl Iterator<Item = String> {
    const PATHS: &[(&str, &str)] = &[
        ("C:\\Portable\\SampleApp\\SampleApp.exe", "/opt/sample-app/sample-app"),
        ("C:\\Portable\\SampleApp", "/opt/sample-app"),
        ("C:\\Temp\\", "/tmp/"),
        ("C:\\Tools", "/opt/tools"),
    ];
    EXAMPLES.iter().filter(move |e| windows || !e.contains("--winget")).map(move |e| {
        PATHS.iter().filter(|_| !windows).fold(e.to_string(), |text, (from, to)| text.replace(from, to))
    })
}

fn after_help(lang: Lang) -> String {
    let examples =
        examples(cfg!(windows)).map(|e| format!("  pcrab {}", e.replace("{note}", &tr!(lang, "help.example_note"))));
    let exits = EXIT_CODES
        .iter()
        .map(|code| format!("  {code:<3} {}", tr!(lang, &format!("help.exit.{code}"))));
    let notes = NOTES
        .iter()
        .map(|note| format!("  - {}", tr!(lang, &format!("help.note_line.{note}"))));
    std::iter::once(tr!(lang, "help.examples"))
        .chain(examples)
        .chain(["".to_string(), tr!(lang, "help.exit_codes")])
        .chain(exits)
        .chain(["".to_string(), tr!(lang, "help.notes")])
        .chain(notes)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn localize(mut cmd: Command, lang: Lang) -> Command {
    // 자동으로 붙는 `help` 명령과 `-h` · `-V`까지 만든 뒤 문구를 넣는다.
    cmd.build();
    describe(cmd, lang, "").after_long_help(after_help(lang))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cli;
    use clap::CommandFactory;

    fn assert_described(cmd: &Command, lang: Lang, path: &str) {
        let about = cmd.get_about().map(ToString::to_string).unwrap_or_default();
        assert!(!about.is_empty() && !about.starts_with("help."), "{lang:?} {path}: {about}");
        cmd.get_arguments().for_each(|arg| {
            let help = arg.get_help().map(ToString::to_string).unwrap_or_default();
            assert!(!help.is_empty() && !help.starts_with("help."), "{lang:?} {path} {}: {help}", arg.get_id());
            assert!(arg.get_help_heading().is_some(), "{path} {}", arg.get_id());
        });
        cmd.get_subcommands()
            .for_each(|sub| assert_described(sub, lang, &format!("{path} {}", sub.get_name())));
    }

    #[test]
    fn every_command_and_argument_has_help_in_each_language() {
        Lang::ALL.into_iter().for_each(|lang| {
            let mut cmd = localize(Cli::command(), lang);
            assert_described(&cmd, lang, "pcrab");
            let long = cmd.render_long_help().to_string();
            assert!(!long.contains("help."), "{long}");
            let hangul = long.chars().any(|c| ('가'..='힣').contains(&c));
            assert_eq!(hangul, lang == Lang::Ko, "{long}");
            ["Usage:", "Options:", "Commands:", "possible values", "Print "]
                .into_iter()
                .filter(|_| lang != Lang::En)
                .for_each(|english| assert!(!long.contains(english), "{long}"));
        });
    }

    #[test]
    fn options_for_the_other_system_are_hidden() {
        let cmd = Cli::command();
        let update = cmd.find_subcommand("update").unwrap();
        let hidden = |id: &str| update.get_arguments().find(|a| a.get_id() == id).unwrap().is_hide_set();
        ["allow_driver_update", "overwrite_modified", "allow_locale_change", "stop_services"]
            .into_iter()
            .for_each(|id| assert_eq!(hidden(id), cfg!(not(windows)), "{id}"));
        assert_eq!(hidden("allow_system_changes"), cfg!(windows));
        ["suggest", "link", "unlink"].into_iter().for_each(|name| {
            let command = cmd.find_subcommand(name).unwrap();
            let winget = command.get_arguments().find(|a| a.get_id() == "winget").unwrap();
            assert_eq!(winget.is_hide_set(), cfg!(not(windows)), "{name}");
        });
        assert!(!hidden("allow_uninstall_previous") && !hidden("allow_scope_change"));
    }

    #[test]
    fn linux_examples_have_no_winget_or_windows_paths() {
        let linux: Vec<String> = examples(false).collect();
        assert!(!linux.iter().any(|e| e.contains("winget") || e.contains('\\')), "{linux:?}");
        assert!(linux.iter().any(|e| e == "register /opt/sample-app/sample-app --dry-run --json"), "{linux:?}");
        assert_eq!(examples(true).count(), EXAMPLES.len());
    }

    #[test]
    fn language_argument_is_found_before_parsing() {
        let args = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(requested_language(&args(&["list", "--lang", "ja"])), Some(LanguageSetting::Ja));
        assert_eq!(requested_language(&args(&["--lang=en", "scan"])), Some(LanguageSetting::En));
        assert_eq!(requested_language(&args(&["scan", "--lang"])), None);
        assert_eq!(requested_language(&args(&["note", "--", "--lang=en"])), None);
    }
}
