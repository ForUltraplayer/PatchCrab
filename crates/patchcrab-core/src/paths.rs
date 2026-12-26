//! @file paths.rs
//! @brief 경로를 비교하고 저장할 때 쓰는 키. 운영체제마다 다른 대소문자와 구분자 규칙을 여기서만 정한다
//!
//! Windows의 키는 이미 저장된 설정과 기록을 찾는 데 쓰므로 바꾸지 않는다(`tests/identity.rs`).

/// 경로 규칙. 두 규칙을 모두 어느 운영체제에서나 시험할 수 있도록 값으로 둔다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStyle {
    /// 대소문자를 구분하지 않고 `/`와 `\`가 같다.
    Windows,
    /// 대소문자를 구분하고 `\`와 따옴표도 파일 이름에 쓰는 글자이다.
    Unix,
}

pub const HOST: PathStyle = if cfg!(windows) { PathStyle::Windows } else { PathStyle::Unix };

impl PathStyle {
    pub const fn separator(self) -> char {
        match self {
            Self::Windows => '\\',
            Self::Unix => '/',
        }
    }

    /// 경로가 들어 있는 글(명령줄 등)에서 [`Self::key`]를 찾을 수 있게 바꾼다.
    pub fn text(self, raw: &str) -> String {
        match self {
            Self::Windows => raw.replace('/', "\\").to_ascii_lowercase(),
            Self::Unix => raw.to_string(),
        }
    }

    /// 같은 파일이면 같은 값이 되는 비교용 키
    pub fn key(self, raw: &str) -> String {
        match self {
            Self::Windows => self.text(raw.trim().trim_matches('"')).trim_end_matches('\\').to_string(),
            Self::Unix => raw.trim_end_matches('/').to_string(),
        }
    }

    /// 폴더 안의 경로가 공통으로 갖는 앞부분. 키 뒤에 구분자를 붙인다.
    pub fn folder_key(self, raw: &str) -> String {
        format!("{}{}", self.key(raw), self.separator())
    }

    /// ID를 만들 때 쓰는 키. Linux에서 대소문자만 다른 두 파일은 서로 다른 프로그램이므로 경로는 그대로 쓴다.
    pub fn id_seed(self, canonical_key: &str) -> String {
        if self == Self::Unix && canonical_key.starts_with("portable:") {
            canonical_key.to_string()
        } else {
            canonical_key.to_ascii_lowercase()
        }
    }
}

pub fn key(raw: &str) -> String {
    HOST.key(raw)
}

pub fn folder_key(raw: &str) -> String {
    HOST.folder_key(raw)
}

/// 시험의 예시 경로(`C:\\Apps\\a.exe`)를 이 운영체제의 절대 경로로 바꾼다. 두 운영체제가 같은 규칙을 같은 시험으로 확인한다.
#[cfg(test)]
pub fn sample(raw: &str) -> String {
    let raw = raw.replace('/', "\\");
    match HOST {
        PathStyle::Windows => raw,
        PathStyle::Unix => raw.get(2..).filter(|_| raw.as_bytes().get(1) == Some(&b':')).unwrap_or(&raw).replace('\\', "/"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_keys_ignore_case_and_separators() {
        let style = PathStyle::Windows;
        assert_eq!(style.key(r#" "C:/Tools/Mirror\Mirror.EXE" "#), r"c:\tools\mirror\mirror.exe");
        assert_eq!(style.folder_key(r"C:\Tools\"), r"c:\tools\");
        assert_eq!(style.id_seed(r"portable:C:\A"), r"portable:c:\a");
    }

    #[test]
    fn unix_keys_keep_every_character_of_a_name() {
        let style = PathStyle::Unix;
        assert_eq!(style.key("/opt/Foo Bar/"), "/opt/Foo Bar");
        assert_ne!(style.key("/opt/Foo/x"), style.key("/opt/foo/x"));
        assert_eq!(style.key(r"/opt/a\b"), r"/opt/a\b");
        assert_eq!(style.folder_key("/"), "/");
        assert_ne!(style.id_seed("portable:/opt/Foo/x"), style.id_seed("portable:/opt/foo/x"));
        // 경로가 아닌 키는 Windows와 같은 ID가 되어야 설정을 옮겨도 이어진다.
        assert_eq!(style.id_seed("npm:@Acme/Cli"), "npm:@acme/cli");
    }
}
