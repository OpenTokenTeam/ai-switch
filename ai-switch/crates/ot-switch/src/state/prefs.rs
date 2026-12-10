//! 本机偏好：明暗选择、网关地址、勾选的工具、API Key，存在 `<配置目录>/ai-switch/prefs.json`
//! （macOS 是 `~/Library/Application Support/ai-switch`）。`cargo run` 和打包的 .app 用同一份。
//! 改名前（OT Switch）的 `<配置目录>/ot-switch/prefs.json` 不再使用，启动时删掉（见 [`remove_legacy`]）。
//! 文件里有 Key，权限设为 0600（仅本人可读写）；不用钥匙串。
//!
//! 读写都是小文件同步 IO，调用方放到后台执行器上。

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::state::apps::{APPS, GW_DEFAULT, default_selection};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemePref {
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs {
    /// None：跟随系统。
    pub theme: Option<ThemePref>,
    /// 上次确定的网关。None：没改过或恢复了默认，用 [`GW_DEFAULT`]。
    pub gateway: Option<String>,
    /// 上次勾选的工具（按 `AppSpec::name`）。None：没有记录，用默认勾选。
    pub tools: Option<Vec<String>>,
    /// 上次配置成功用的 API Key，启动时自动填入。
    pub key: Option<String>,
}

/// 偏好目录名。
const DIR: &str = "ai-switch";
/// 改名为 AI Switch 之前的偏好目录名。
const LEGACY_DIR: &str = "ot-switch";

fn path() -> Option<PathBuf> {
    let base = dirs::config_dir()?;
    remove_legacy(&base.join(LEGACY_DIR));
    Some(base.join(DIR).join("prefs.json"))
}

/// 删掉改名前的偏好（`ot-switch/prefs.json`，里面有 Key）。不搬到新目录：0.0.8 起新老用户都从默认开始。
fn remove_legacy(dir: &Path) {
    let _ = std::fs::remove_file(dir.join("prefs.json"));
    let _ = std::fs::remove_dir(dir); // 只删空目录
}

impl Prefs {
    pub fn load() -> Self {
        path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            self.save_to(&p);
        }
    }

    fn load_from(p: &Path) -> Self {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .map(|v| Self::from_json(&v))
            .unwrap_or_default()
    }

    fn save_to(&self, p: &Path) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let body = serde_json::to_string_pretty(&self.to_json()).unwrap_or_default();
        if let Err(e) = write_private(p, body.as_bytes()) {
            eprintln!("[prefs] 保存 {} 失败：{e}", p.display());
        }
    }

    /// 启动时显示的网关。
    pub fn gateway(&self) -> String {
        self.gateway.clone().unwrap_or_else(|| GW_DEFAULT.into())
    }

    /// 记住网关；默认地址不单独记，以后默认地址变了跟着变。
    pub fn set_gateway(&mut self, gw: &str) {
        self.gateway = (gw != GW_DEFAULT).then(|| gw.to_string());
    }

    /// 按 `APPS` 顺序的勾选状态。没有记录时用默认勾选；记录里已经没有的工具（如 Atomcode）忽略。
    /// 旧版本分开记的 Claude Code / Claude Desktop 任一勾过，就算勾了「Claude」。
    pub fn selection(&self) -> Vec<bool> {
        match &self.tools {
            None => default_selection(),
            Some(names) => APPS
                .iter()
                .map(|a| {
                    names
                        .iter()
                        .any(|n| n == a.name || a.aliases.contains(&n.as_str()))
                })
                .collect(),
        }
    }

    pub fn set_selection(&mut self, sel: &[bool]) {
        self.tools = Some(
            APPS.iter()
                .zip(sel)
                .filter(|(_, on)| **on)
                .map(|(a, _)| a.name.to_string())
                .collect(),
        );
    }

    /// 记住配置成功用的 Key；空的不记。
    pub fn set_key(&mut self, key: &str) {
        let key = key.trim();
        self.key = (!key.is_empty()).then(|| key.to_string());
    }

    /// 旧版本存过的 `window`（窗口位置大小）忽略：窗口大小现在固定，每次居中打开。
    fn from_json(v: &Value) -> Self {
        let theme = match v.get("theme").and_then(Value::as_str) {
            Some("light") => Some(ThemePref::Light),
            Some("dark") => Some(ThemePref::Dark),
            _ => None,
        };
        let gateway = v
            .get("gateway")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let tools = v.get("tools").and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        });
        let key = v
            .get("key")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Self {
            theme,
            gateway,
            tools,
            key,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "theme": match self.theme {
                Some(ThemePref::Light) => Some("light"),
                Some(ThemePref::Dark) => Some("dark"),
                None => None,
            },
            "gateway": self.gateway,
            "tools": self.tools,
            "key": self.key,
        })
    }
}

/// 写入只有本人可读写的文件：新建时就是 0600，旧版本留下的 0644 文件先改权限再写内容。
#[cfg(unix)]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(p)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(body)
}

/// Windows：配置目录（AppData）本来就只有本人能访问。
#[cfg(not(unix))]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    std::fs::write(p, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip() {
        let p = Prefs {
            theme: Some(ThemePref::Dark),
            gateway: Some("https://gw.example.com".into()),
            tools: Some(vec!["Codex".into(), "PI".into()]),
            key: Some("sk-ot-test".into()),
        };
        assert_eq!(Prefs::from_json(&p.to_json()), p);
        assert_eq!(Prefs::from_json(&json!({})), Prefs::default());
        // 旧版本存的窗口位置大小不再读取，也不再写回
        let old = json!({"window": {"x": 0, "y": 0, "w": 700, "h": 800}, "theme": "light"});
        let p = Prefs::from_json(&old);
        assert_eq!(p.theme, Some(ThemePref::Light));
        assert!(p.to_json().get("window").is_none());
    }

    #[test]
    fn removes_legacy_prefs() {
        let base = std::env::temp_dir().join(format!("ot-switch-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let old = base.join(LEGACY_DIR);
        let p = Prefs { key: Some("sk-old".into()), ..Default::default() };
        p.save_to(&old.join("prefs.json"));
        remove_legacy(&old);
        assert!(!old.exists(), "旧偏好和旧目录都应删掉");
        // 旧目录里还有别的文件：只删 prefs.json，不删目录
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("other"), b"x").unwrap();
        p.save_to(&old.join("prefs.json"));
        remove_legacy(&old);
        assert!(!old.join("prefs.json").exists() && old.join("other").exists());
        // 没有旧目录：什么都不做
        let _ = std::fs::remove_dir_all(&base);
        remove_legacy(&old);
    }

    #[test]
    fn file_round_trip() {
        let dir = std::env::temp_dir().join(format!("ot-switch-prefs-{}", std::process::id()));
        let file = dir.join("sub").join("prefs.json");
        // 没有文件：全是默认
        assert_eq!(Prefs::load_from(&file), Prefs::default());

        let mut p = Prefs::default();
        p.set_gateway("https://gw.example.com");
        p.set_selection(
            &APPS
                .iter()
                .map(|a| a.name == "Gemini CLI" || a.name == "Hermes")
                .collect::<Vec<_>>(),
        );
        p.save_to(&file);
        let back = Prefs::load_from(&file);
        assert_eq!(back, p);
        assert_eq!(back.gateway(), "https://gw.example.com");
        let on: Vec<&str> = APPS
            .iter()
            .zip(back.selection())
            .filter(|(_, s)| *s)
            .map(|(a, _)| a.name)
            .collect();
        assert_eq!(on, ["Gemini CLI", "Hermes"]);

        // 坏文件当没有记录
        std::fs::write(&file, "{not json").unwrap();
        assert_eq!(Prefs::load_from(&file), Prefs::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_saved_private() {
        let dir = std::env::temp_dir().join(format!("ot-switch-key-{}", std::process::id()));
        let file = dir.join("prefs.json");
        let _ = std::fs::create_dir_all(&dir);
        // 旧版本留下的 0644 文件
        std::fs::write(&file, "{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        let mut p = Prefs::default();
        p.set_key("  sk-ot-abcdef  ");
        assert_eq!(p.key.as_deref(), Some("sk-ot-abcdef"));
        p.save_to(&file);
        assert_eq!(Prefs::load_from(&file).key.as_deref(), Some("sk-ot-abcdef"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // 换了新 Key 以新的为准；空 Key 不记
        p.set_key("sk-ot-new123");
        p.save_to(&file);
        assert_eq!(Prefs::load_from(&file).key.as_deref(), Some("sk-ot-new123"));
        p.set_key("  ");
        assert_eq!(p.key, None);
        assert_eq!(Prefs::from_json(&json!({"key": ""})).key, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_record_uses_defaults() {
        let p = Prefs::default();
        assert_eq!(p.gateway(), GW_DEFAULT);
        assert_eq!(p.selection(), default_selection());
        // 空网关也当没有记录
        assert_eq!(
            Prefs::from_json(&json!({"gateway": "  "})).gateway(),
            GW_DEFAULT
        );
    }

    #[test]
    fn reset_gateway_saves_default() {
        let mut p = Prefs::default();
        p.set_gateway("https://gw.example.com");
        p.set_gateway(GW_DEFAULT);
        assert_eq!(p.gateway, None);
        assert_eq!(Prefs::from_json(&p.to_json()).gateway(), GW_DEFAULT);
    }

    #[test]
    fn old_claude_records_migrate() {
        let on = |v: Value| -> Vec<&str> {
            APPS.iter()
                .zip(Prefs::from_json(&v).selection())
                .filter(|(_, s)| *s)
                .map(|(a, _)| a.name)
                .collect()
        };
        assert_eq!(on(json!({"tools": ["Claude Code", "Codex"]})), ["Claude", "Codex"]);
        assert_eq!(on(json!({"tools": ["Claude Desktop"]})), ["Claude"]);
        assert_eq!(
            on(json!({"tools": ["Claude Code", "Claude Desktop", "PI"]})),
            ["Claude", "PI"]
        );
        assert_eq!(on(json!({"tools": ["Gemini CLI"]})), ["Gemini CLI"]);
        // 写回时用新名称
        let mut p = Prefs::from_json(&json!({"tools": ["Claude Desktop", "Hermes"]}));
        let sel = p.selection();
        p.set_selection(&sel);
        assert_eq!(p.tools, Some(vec!["Claude".into(), "Hermes".into()]));
    }

    #[test]
    fn unknown_tools_ignored() {
        let p = Prefs::from_json(&json!({"tools": ["Atomcode", "Codex", 3, "OpenClaw"]}));
        let on: Vec<&str> = APPS
            .iter()
            .zip(p.selection())
            .filter(|(_, s)| *s)
            .map(|(a, _)| a.name)
            .collect();
        assert_eq!(on, ["Codex", "OpenClaw"]);
        // 全部取消也是一条记录，不回落到默认勾选
        let mut p = Prefs::default();
        p.set_selection(&vec![false; APPS.len()]);
        assert!(p.selection().iter().all(|s| !s));
        assert_eq!(
            Prefs::from_json(&p.to_json()).selection(),
            vec![false; APPS.len()]
        );
    }
}
