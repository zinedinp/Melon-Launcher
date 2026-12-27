//! Which graphics APIs a Melon client draws with (`melon --apis`): DirectX is offered and
//! asked for only where the client has it.

use crate::cdn;
use crate::store::settings::{GraphicsApi, Settings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// Every client had these before it could be asked.
const ALWAYS: [GraphicsApi; 2] = [GraphicsApi::Vulkan, GraphicsApi::OpenGl];

/// A client file as it was when it answered.
type Asked = (PathBuf, Option<SystemTime>);

fn answers() -> &'static Mutex<HashMap<Asked, Vec<GraphicsApi>>> {
    static ANSWERS: OnceLock<Mutex<HashMap<Asked, Vec<GraphicsApi>>>> = OnceLock::new();
    ANSWERS.get_or_init(Mutex::default)
}

/// The APIs of `client`; it is run once for as long as its file stays the same.
pub fn of(client: &Path) -> Vec<GraphicsApi> {
    let changed = std::fs::metadata(client).and_then(|m| m.modified()).ok();
    let key = (client.to_owned(), changed);
    if let Some(known) = answers().lock().ok().and_then(|a| a.get(&key).cloned()) {
        return known;
    }
    let apis = ask(client);
    if let Ok(mut answers) = answers().lock() {
        answers.insert(key, apis.clone());
    }
    apis
}

fn ask(client: &Path) -> Vec<GraphicsApi> {
    let mut cmd = Command::new(client);
    // A client too old for `--apis` would start the game: the `--connect` without its address
    // is an error it stops at first.
    cmd.args(["--apis", "--connect"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => parse(&String::from_utf8_lossy(&out.stdout)),
        _ => ALWAYS.to_vec(),
    }
}

/// One flag a line; those of a newer client than this launcher are left out.
fn parse(text: &str) -> Vec<GraphicsApi> {
    let listed: Vec<&str> = text.lines().map(str::trim).collect();
    GraphicsApi::ALL
        .into_iter()
        .filter(|api| listed.contains(&api.flag()))
        .collect()
}

/// The APIs at least one client on disk has. Runs the clients: not for the UI's thread.
pub fn on_disk(home: &Path, settings: &Settings) -> Vec<GraphicsApi> {
    let clients = cdn::installed_versions(home)
        .into_iter()
        .map(|version| cdn::game_path(home, &version))
        .chain(settings.local_binary(home));
    let mut found = ALWAYS.to_vec();
    // Nothing else can be missing elsewhere.
    if cfg!(windows) {
        for client in clients {
            found.extend(of(&client));
            if GraphicsApi::ALL.iter().all(|api| found.contains(api)) {
                break;
            }
        }
    }
    GraphicsApi::ALL
        .into_iter()
        .filter(|api| found.contains(api))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clients_answer_is_read() {
        assert_eq!(
            parse("vulkan\r\ndirectx12\r\ndirectx11\r\nmetal\r\n"),
            [
                GraphicsApi::Vulkan,
                GraphicsApi::DirectX12,
                GraphicsApi::DirectX11
            ]
        );
        assert_eq!(parse(""), []);
    }

    #[test]
    fn a_client_that_does_not_answer_has_what_all_have() {
        assert_eq!(ask(Path::new("no such client")), ALWAYS);
    }
}
