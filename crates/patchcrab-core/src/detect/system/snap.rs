//! @file snap.rs
//! @brief snapd에 직접 물어 설치된 snap과 새 리비전을 읽음. 기반 snap은 앱과 함께 관리되므로 보여 주지 않음

use super::{SystemRawEntry, Tools, Update, new_package};
use crate::model::{SystemManager, SystemPackage, ToolScanErrorCode};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Snap {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    version: String,
    revision: String,
    #[serde(default)]
    status: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    tracking_channel: Option<String>,
    #[serde(default)]
    publisher: Option<Publisher>,
    /// 보류가 끝나는 시각
    #[serde(default)]
    hold: Option<String>,
    /// 실행 중이라 미룬 업데이트가 있을 때만 있다.
    #[serde(default)]
    refresh_inhibit: Option<serde_json::Map<String, serde_json::Value>>,
    /// 실행할 수 있는 명령. 다른 snap에 파일만 주는 snap에는 없다.
    #[serde(default)]
    apps: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    website: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Publisher {
    display_name: String,
}

#[derive(Deserialize)]
struct Reply {
    #[serde(rename = "type")]
    kind: String,
    result: serde_json::Value,
}

/// 사용자가 쓰는 snap. `core22` 같은 기반, 테마처럼 파일만 주는 snap, snapd 자신은 뺀다.
pub async fn scan(tools: &Tools) -> Result<Vec<SystemRawEntry>, ToolScanErrorCode> {
    Ok(scan_all(tools).await?.into_iter().filter(|e| !e.info.essential).collect())
}

pub async fn scan_all(tools: &Tools) -> Result<Vec<SystemRawEntry>, ToolScanErrorCode> {
    // snapd가 실행되지 않는 PC에서는 소켓이 없거나 연결되지 않는다.
    match ask(tools, "/v2/snaps").await? {
        Some(body) => parse_installed(&body),
        None => Ok(Vec::new()),
    }
}

pub async fn updates(tools: &Tools) -> Result<Vec<Update>, ToolScanErrorCode> {
    match ask(tools, "/v2/find?select=refresh").await? {
        Some(body) => Ok(parse_snaps(&body)?
            .into_iter()
            .map(|s| Update { name: s.name, branch: None, version: Some(s.version), revision: Some(s.revision), runtime: None })
            .collect()),
        None => Err(ToolScanErrorCode::CommandFailed),
    }
}

fn parse_snaps(body: &str) -> Result<Vec<Snap>, ToolScanErrorCode> {
    let reply: Reply = serde_json::from_str(body).map_err(|_| ToolScanErrorCode::InvalidOutput)?;
    if reply.kind != "sync" {
        return Err(ToolScanErrorCode::CommandFailed);
    }
    serde_json::from_value(reply.result).map_err(|_| ToolScanErrorCode::InvalidOutput)
}

fn parse_installed(body: &str) -> Result<Vec<SystemRawEntry>, ToolScanErrorCode> {
    let some = |text: String| Some(text).filter(|t| !t.is_empty());
    Ok(parse_snaps(body)?
        .into_iter()
        .filter(|s| s.status == "active")
        .map(|s| SystemRawEntry {
            info: SystemPackage {
                origin: s.tracking_channel,
                revision: Some(s.revision),
                held: s.hold.is_some(),
                auto_update: true,
                waiting_for_close: s.refresh_inhibit.is_some_and(|inhibit| !inhibit.is_empty()),
                essential: s.kind != "app" || s.apps.is_none_or(|apps| apps.is_empty()),
                ..new_package(SystemManager::Snap, &s.name)
            },
            version: some(s.version),
            title: some(s.title),
            publisher: s.publisher.map(|p| p.display_name),
            description: some(s.summary),
            homepage: s.website,
            install_location: Some(format!("/snap/{}", s.name)),
            executable_path: None,
            icon: None,
        })
        .collect())
}

/// 연결할 수 없으면 `None`이다.
#[cfg(unix)]
async fn ask(tools: &Tools, path: &str) -> Result<Option<String>, ToolScanErrorCode> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let (socket, path) = (tools.file("/run/snapd.socket"), path.to_string());
    tokio::task::spawn_blocking(move || {
        let Ok(mut stream) = UnixStream::connect(socket) else {
            return Ok(None);
        };
        let failed = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => ToolScanErrorCode::Timeout,
            _ => ToolScanErrorCode::CommandFailed,
        };
        stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(failed)?;
        // HTTP/1.0은 답을 나누어 보내지 않고 다 보내면 연결을 닫는다.
        write!(stream, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").map_err(failed)?;
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).map_err(failed)?;
        let reply = String::from_utf8(reply).map_err(|_| ToolScanErrorCode::InvalidOutput)?;
        reply.split_once("\r\n\r\n").map(|(_, body)| Some(body.to_string())).ok_or(ToolScanErrorCode::InvalidOutput)
    })
    .await
    .map_err(|_| ToolScanErrorCode::CommandFailed)?
}

#[cfg(not(unix))]
async fn ask(_tools: &Tools, _path: &str) -> Result<Option<String>, ToolScanErrorCode> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_holds_waiting_updates_and_marks_base_snaps() {
        let snap = |name: &str, kind: &str, extra: serde_json::Value| {
            let mut snap = serde_json::json!({
                "name": name, "title": name, "summary": "s", "version": "1", "revision": "7", "status": "active", "type": kind,
                "tracking-channel": "latest/stable", "publisher": {"display-name": "Acme"}, "apps": [{"name": name}]
            });
            snap.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            snap
        };
        let body = serde_json::json!({"type": "sync", "status-code": 200, "result": [
            snap("demo", "app", serde_json::json!({"hold": "2026-12-28T14:19:38+09:00"})),
            snap("busy", "app", serde_json::json!({"refresh-inhibit": {"proceed-time": "2027-01-01T00:00:00Z"}})),
            snap("core22", "base", serde_json::json!({"apps": null})),
            snap("gtk-common-themes", "app", serde_json::json!({"apps": [], "refresh-inhibit": {}})),
        ]});
        let found = parse_installed(&body.to_string()).unwrap();
        assert!(found[0].info.held && !found[0].info.waiting_for_close);
        assert!(found[1].info.waiting_for_close && !found[1].info.held);
        assert_eq!(found.iter().map(|e| e.info.essential).collect::<Vec<_>>(), [false, false, true, true]);
        assert!(!found[3].info.waiting_for_close);
        let error = r#"{"type":"error","status-code":500,"result":{"message":"cannot connect"}}"#;
        assert_eq!(parse_snaps(error).unwrap_err(), ToolScanErrorCode::CommandFailed);
    }
}
