//! @file installer_zip.rs
//! @brief ZIP에서 하나뿐인 설치 파일을 꺼냄. 설치된 프로그램의 정보 없이 부를 수 있음

use crate::update::verify::{self, ZipLimits};
use crate::{PatchCrabError, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// 실행할 수 있는 형식. 이 가운데 하나만 들어 있어야 무엇을 실행할지 정할 수 있다.
const EXECUTABLE: [&str; 13] =
    ["exe", "msi", "bat", "cmd", "ps1", "com", "scr", "vbs", "js", "msix", "msixbundle", "appx", "appxbundle"];

/// `zip`을 `dest`에 풀고 안에 든 설치 파일의 경로를 돌려준다.
/// 실행 파일이 둘 이상이면 무엇을 실행할지 정하지 않고 오류로 알린다.
pub fn extract(zip: &Path, dest: &Path, limits: &ZipLimits) -> Result<PathBuf> {
    let root = verify::extract_zip_safely(zip, dest, limits)?;
    let mut found = Vec::new();
    collect(&root, &mut found)?;
    match found.as_slice() {
        [file] if ["exe", "msi"].iter().any(|ext| has_extension(file, ext)) => Ok(file.clone()),
        [] | [_] => Err(PatchCrabError::InvalidInput(msg!(InstallerZipEmpty))),
        many => {
            let names: Vec<_> = many.iter().take(5).map(|f| file_name(f)).collect();
            Err(PatchCrabError::InvalidInput(msg!(InstallerZipSeveral, count = many.len(), files = names.join(", "))))
        }
    }
}

pub fn is_msi(file: &Path) -> bool {
    has_extension(file, "msi")
}

fn has_extension(file: &Path, wanted: &str) -> bool {
    file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(wanted))
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn collect(dir: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, found)?;
        } else if EXECUTABLE.iter().any(|ext| has_extension(&path, ext)) {
            found.push(path);
        }
    }
    found.sort();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 압축 파일에서 꺼낸 파일의 이름. 정하지 못하면 이유의 코드이다.
    fn chosen(files: &[&str]) -> std::result::Result<String, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for name in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(b"sample").unwrap();
        }
        writer.finish().unwrap();
        extract(&path, &dir.path().join("out"), &ZipLimits::default()).map(|f| file_name(&f)).map_err(|e| match e {
            PatchCrabError::InvalidInput(reason) => reason.code.as_str().to_string(),
            other => other.to_string(),
        })
    }

    #[test]
    fn takes_out_only_a_single_installer() {
        let ok = |name: &str| Ok(name.to_string());
        let refused = |code: &str| Err(code.to_string());
        assert_eq!(chosen(&["CapFrameXBootstrapper.exe"]), ok("CapFrameXBootstrapper.exe"));
        assert_eq!(chosen(&["sample/Setup.exe", "sample/README.txt"]), ok("Setup.exe"));
        assert_eq!(chosen(&["Sample 설치 1.2.MSI", "라이선스.txt"]), ok("Sample 설치 1.2.MSI"));
        assert_eq!(chosen(&["setup.exe", "Sample.msi"]), refused("installer_zip_several"));
        assert_eq!(chosen(&["setup.exe", "tools/helper.CMD"]), refused("installer_zip_several"));
        assert_eq!(chosen(&["install.bat"]), refused("installer_zip_empty"));
        assert_eq!(chosen(&["README.txt"]), refused("installer_zip_empty"));
        assert_eq!(chosen(&["../setup.exe"]), refused("zip_path_escape"));
    }
}
