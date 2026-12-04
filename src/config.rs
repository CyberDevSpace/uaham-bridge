//! Settings, kept in `uaham-bridge.json`.
//!
//! The file of the Go bridge is read as it is: its `udpPort`, `wsPort` and
//! `resend` mean the same here, so an operator updated from 1.x keeps their
//! ports. It lived beside the executable; a file found there is still used
//! there, and a new one goes to the user's settings folder, which an installed
//! program can always write to.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const FILE_NAME: &str = "uaham-bridge.json";
pub const DEFAULT_WSJTX_PORT: u16 = 2237;
pub const DEFAULT_N1MM_PORT: u16 = 12060;
pub const DEFAULT_WS_PORT: u16 = 8080;
/// How many programs WSJT-X packets can be repeated to.
pub const RESEND_SLOTS: usize = 3;

/// One forwarding slot. A switched-off slot keeps its port, so the number is
/// still there when it is switched on again.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResendTarget {
    pub enabled: bool,
    pub port: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// The UDP port WSJT-X, JTDX or WSJT-Z report to. `udpPort`, as in 1.x.
    pub udp_port: u16,
    pub wsjtx_enabled: bool,
    pub n1mm_port: u16,
    pub n1mm_enabled: bool,
    /// The port the platform's log page connects to.
    pub ws_port: u16,
    /// Take packets from other computers too. Off, only this computer's
    /// programs reach the bridge, and nobody else on the network can slip a
    /// contact into the award log.
    pub accept_network: bool,
    pub resend: Vec<ResendTarget>,
    pub check_updates: bool,
    /// `uk` or `en`; `None` follows the system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Hide to the tray when the window is closed, instead of quitting.
    pub close_to_tray: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            udp_port: DEFAULT_WSJTX_PORT,
            wsjtx_enabled: true,
            n1mm_port: DEFAULT_N1MM_PORT,
            n1mm_enabled: true,
            ws_port: DEFAULT_WS_PORT,
            accept_network: false,
            resend: vec![ResendTarget::default(); RESEND_SLOTS],
            check_updates: true,
            language: None,
            close_to_tray: true,
        }
    }
}

impl Config {
    /// The settings from the file, or the defaults if there is none or it
    /// cannot be read. Returns where the file is, to save to the same place.
    pub fn load() -> (Self, PathBuf) {
        let path = path();
        let config = std::fs::read(&path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Config>(&raw).ok())
            .unwrap_or_default()
            .normalized();
        (config, path)
    }

    pub fn save(&self, path: &PathBuf) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut raw = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        raw.push(b'\n');
        std::fs::write(path, raw)
    }

    /// Exactly [`RESEND_SLOTS`] forwarding slots.
    pub fn normalized(mut self) -> Self {
        self.resend.resize(RESEND_SLOTS, ResendTarget::default());
        self
    }

    /// Why these settings cannot be applied, in words for the operator.
    pub fn problem(&self) -> Option<Problem> {
        if self.wsjtx_enabled
            && self.n1mm_enabled
            && self.udp_port != 0
            && self.udp_port == self.n1mm_port
        {
            return Some(Problem::SameUdpPort(self.udp_port));
        }
        let mut seen = Vec::new();
        for target in self.resend.iter().filter(|t| t.enabled) {
            if target.port == 0 {
                return Some(Problem::ResendWithoutPort);
            }
            if self.wsjtx_enabled && target.port == self.udp_port {
                return Some(Problem::ResendToItself(target.port));
            }
            if seen.contains(&target.port) {
                return Some(Problem::ResendTwice(target.port));
            }
            seen.push(target.port);
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    SameUdpPort(u16),
    ResendWithoutPort,
    ResendToItself(u16),
    ResendTwice(u16),
}

/// Beside the executable if a file is already there, the user's settings
/// folder otherwise.
fn path() -> PathBuf {
    if let Some(beside) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(FILE_NAME)))
        && beside.is_file()
    {
        return beside;
    }
    settings_dir().join(FILE_NAME)
}

fn settings_dir() -> PathBuf {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        if let Some(appdata) = env("APPDATA") {
            return appdata.join("UaHam Bridge");
        }
    } else if cfg!(target_os = "macos") {
        if let Some(home) = env("HOME") {
            return home.join("Library/Application Support/UaHam Bridge");
        }
    } else if let Some(base) =
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    {
        return base.join("uaham-bridge");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_file_the_go_bridge_wrote() {
        let raw = r#"{ "udpPort": 2238, "wsPort": 8081, "resend": [ { "enabled": true, "port": 2239 } ] }"#;
        let config = serde_json::from_str::<Config>(raw).unwrap().normalized();
        assert_eq!(config.udp_port, 2238);
        assert_eq!(config.ws_port, 8081);
        assert_eq!(config.resend.len(), RESEND_SLOTS);
        assert_eq!(
            config.resend[0],
            ResendTarget {
                enabled: true,
                port: 2239
            }
        );
        assert!(
            config.wsjtx_enabled && config.n1mm_enabled,
            "what 1.x did not know is on"
        );
        assert_eq!(config.n1mm_port, DEFAULT_N1MM_PORT);
    }

    #[test]
    fn refuses_what_cannot_work() {
        let mut config = Config {
            n1mm_port: 2237,
            ..Default::default()
        };
        assert_eq!(config.problem(), Some(Problem::SameUdpPort(2237)));
        config.n1mm_port = 12060;
        config.resend[0] = ResendTarget {
            enabled: true,
            port: 2237,
        };
        assert_eq!(config.problem(), Some(Problem::ResendToItself(2237)));
        config.resend[0].port = 2238;
        config.resend[1] = ResendTarget {
            enabled: true,
            port: 2238,
        };
        assert_eq!(config.problem(), Some(Problem::ResendTwice(2238)));
        config.resend[1] = ResendTarget {
            enabled: true,
            port: 0,
        };
        assert_eq!(config.problem(), Some(Problem::ResendWithoutPort));
        config.resend[1].enabled = false;
        assert_eq!(config.problem(), None);
    }
}
