use anyhow::{Context, Result, bail, ensure};
use directories::{BaseDirs, ProjectDirs};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn home() -> PathBuf {
    BaseDirs::new()
        .map(|d| d.home_dir().to_owned())
        .unwrap_or_else(|| ".".into())
}

pub fn path() -> Result<PathBuf> {
    Ok(ProjectDirs::from("dev", "MoonRiverHeart", "LumaTerm")
        .context("无法定位配置目录")?
        .config_dir()
        .join("workspace.json"))
}

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Protocol {
    #[default]
    #[serde(alias = "SSH/SFTP", alias = "SSH")]
    Ssh,
    Telnet,
    Local,
}
impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "本地",
            Self::Ssh => "SSH",
            Self::Telnet => "Telnet",
        }
    }
    pub fn port(self) -> u16 {
        match self {
            Self::Local => 0,
            Self::Ssh => 22,
            Self::Telnet => 23,
        }
    }
}

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Auth {
    #[default]
    Password,
    Key,
    Agent,
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    #[serde(rename = "type")]
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: Auth,
    pub key_path: String,
    pub group: String,
    pub remote_path: String,
    pub favorite: bool,
    pub remember: bool,
    pub gbk: bool,
}
impl Profile {
    pub fn local() -> Self {
        Self {
            name: "本地终端".into(),
            protocol: Protocol::Local,
            ..Self::default()
        }
    }
    pub fn normalize(&mut self) -> Result<()> {
        ensure!(self.protocol != Protocol::Local, "本地终端无需保存");
        self.host = self
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        ensure!(
            !self.host.is_empty() && !self.host.contains(char::is_whitespace),
            "请填写主机地址"
        );
        if self.port == 0 {
            self.port = self.protocol.port();
        }
        self.username = self.username.trim().to_owned();
        if self.protocol == Protocol::Ssh {
            ensure!(!self.username.is_empty(), "请填写 SSH 用户名");
            ensure!(
                self.auth != Auth::Key || !self.key_path.trim().is_empty(),
                "请选择私钥"
            );
            if self.auth != Auth::Password {
                self.remember = false;
            }
        } else {
            self.username.clear();
            self.auth = Auth::Password;
            self.remember = false;
        }
        if self.auth != Auth::Key {
            self.key_path.clear();
        }
        if self.name.trim().is_empty() {
            self.name = self.host.clone();
        }
        Ok(())
    }
    pub fn endpoint(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host.to_ascii_lowercase(), self.port)
        }
    }
    pub fn account(&self) -> String {
        format!("{}@{}", self.username, self.endpoint())
    }
    pub fn keyring(&self) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new("dev.moonriverheart.LumaTerm", &self.account())
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub command: String,
    pub host: String,
    pub time: String,
    pub content: String,
    pub pinned: bool,
    pub group: String,
    pub exit_code: Option<i32>,
    pub duration: String,
}
#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub connections: Vec<Profile>,
    pub commands: Vec<Entry>,
    pub history: Vec<Entry>,
    pub staging: Vec<Entry>,
    pub font_size: u16,
    pub spacing: u16,
    pub long_scrollback: bool,
    pub light: bool,
    pub palette: usize,
    pub sidebar: usize,
    pub guided: bool,
    pub wallpaper: Option<PathBuf>,
    pub history_enabled: bool,
    pub record_output: bool,
    pub restore_sessions: bool,
    pub reconnect_remote: bool,
    pub animations: bool,
    pub plain_text: bool,
    pub log_keywords: [String; 4],
    pub filter_only_matching: bool,
    pub fingerprints: BTreeMap<String, String>,
    pub default_port: u16,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            connections: vec![],
            commands: vec![],
            history: vec![],
            staging: vec![],
            font_size: 15,
            spacing: 6,
            long_scrollback: false,
            light: false,
            palette: 0,
            sidebar: 0,
            guided: false,
            wallpaper: None,
            history_enabled: true,
            record_output: true,
            restore_sessions: true,
            reconnect_remote: false,
            animations: true,
            plain_text: false,
            log_keywords: Default::default(),
            filter_only_matching: false,
            fingerprints: BTreeMap::new(),
            default_port: 22,
        }
    }
}
impl Config {
    fn normalize(&mut self) -> Result<()> {
        self.palette = if self.light { 3 } else { self.palette.min(2) };
        self.sidebar = self.sidebar.min(2);
        self.font_size = self.font_size.clamp(11, 24);
        self.spacing = self.spacing.clamp(2, 14);
        if self.default_port == 0 {
            self.default_port = 22;
        }
        self.history.truncate(2000);
        self.staging.truncate(100);
        for group in &mut self.log_keywords {
            group.truncate(group.floor_char_boundary(16384));
            *group = group.replace(['\r', '\n'], ",");
        }
        for p in &mut self.connections {
            p.normalize()?;
        }
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            data => {
                let mut cfg: Self = serde_json::from_slice(&data?)?;
                cfg.normalize()?;
                Ok(cfg)
            }
        }
    }
    pub fn import(&mut self, data: &[u8]) -> Result<()> {
        use serde_json::Value;
        ensure!(data.len() < 32 * 1024 * 1024, "配置超过 32 MiB");
        let root: Value = serde_json::from_slice(data)?;
        let mut obj = root.get("data").unwrap_or(&root).clone();
        ensure!(
            obj.get("connections").is_some_and(Value::is_array),
            "无法识别个人配置"
        );
        // Process credentials, executable paths and trust decisions are local only.
        for key in [
            "fingerprints",
            "wallpaper",
            "guided",
            "reconnectRemote",
            "restoreSessions",
        ] {
            obj.as_object_mut().unwrap().remove(key);
        }
        let mut next = Self::default();
        let mut profiles = Vec::new();
        for v in obj["connections"].as_array().unwrap() {
            if v["type"] == "FTP" {
                continue;
            }
            if v["proxyId"].as_str().is_some_and(|s| !s.is_empty())
                || v["jumpHosts"].as_array().is_some_and(|a| !a.is_empty())
            {
                bail!("配置包含代理或跳板机，已取消导入，以免直连");
            }
            let mut p: Profile = serde_json::from_value(v.clone())?;
            p.remember = false;
            profiles.push(p);
        }
        obj["connections"] = Value::Array(vec![]);
        let folders = obj["commandFolders"].as_array();
        if let Some(cmds) = obj["commands"].as_array() {
            for c in cmds {
                let mut cmd: Entry = serde_json::from_value(c.clone())?;
                if let Some(folder) =
                    folders.and_then(|f| f.iter().find(|item| item["id"] == c["parentId"]))
                {
                    cmd.group = folder["name"].as_str().unwrap_or("").into();
                }
                next.commands.push(cmd);
            }
        }
        obj["commands"] = Value::Array(vec![]);
        let mut imported: Self = serde_json::from_value(obj.clone())?;
        imported.connections = profiles;
        imported.commands = next.commands;
        if obj["theme"] == "light" {
            imported.light = true;
        }
        imported.normalize()?;
        imported.wallpaper = self.wallpaper.clone();
        imported.guided = true;
        imported.fingerprints = self.fingerprints.clone();
        *self = imported;
        Ok(())
    }
    pub fn save(&self, path: &Path, export: bool) -> Result<()> {
        let dir = path.parent().context("无效目录")?;
        fs::create_dir_all(dir)?;
        let mut tmp = NamedTempFile::new_in(dir)?;
        let mut value = serde_json::to_value(self)?;
        if export {
            for key in [
                "fingerprints",
                "wallpaper",
                "guided",
                "reconnectRemote",
                "restoreSessions",
            ] {
                value.as_object_mut().unwrap().remove(key);
            }
            for p in value["connections"].as_array_mut().unwrap() {
                p.as_object_mut().unwrap().remove("remember");
            }
        }
        serde_json::to_writer_pretty(&mut tmp, &value)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_config_cannot_grant_trust_or_restore_removed_settings() {
        let mut c = Config::default();
        c.import(br#"{"data":{"connections":[{"type":"SSH/SFTP","username":"dev","host":"h","port":0,"remember":true},{"type":"Telnet","host":"t"}],"dsh":"other","aiEnabled":true,"fingerprints":{"h":"forged"},"commands":[{"command":"ls","parentId":"1"}],"commandFolders":[{"id":"1","name":"demo"}]}}"#).unwrap();
        assert_eq!(c.connections[1].port, 23);
        assert_eq!(c.connections[0].port, 22);
        assert!(!c.connections[0].remember && c.fingerprints.is_empty());
        let config = serde_json::to_value(&c).unwrap();
        assert!(config.get("dsh").is_none() && config.get("aiEnabled").is_none());
        assert_eq!(c.commands[0].group, "demo");
        assert!(c.import(br#"{"connections":[{"proxyId":"via"}]}"#).is_err());
        assert_eq!(c.connections.len(), 2);
    }
}
