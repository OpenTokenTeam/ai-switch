//! 工具注册表：加一个工具 = 往 `APPS` 里加一项，界面自己长出来。
//!
//! 配置逻辑在 opentoken-core，这里只放界面需要的名称、标识和品牌色。

use opentoken_core::services::coexist::CoexistTool;

use crate::state::configure::Tool;
use crate::ui::icons;

/// 桌面端的默认网关，取本包渠道的地址（见 [`channel`](crate::state::channel)；CLI 仍是 core 的 `DEFAULT_BASE_URL`）。
/// 和 core 默认值不同，所以保存时总是显式传地址：
/// Claude Code / Claude Desktop / Gemini CLI 用网关本身，其它工具用 `<网关>/v1`（见 [`Tool::endpoint`]）。
pub const GW_DEFAULT: &str = crate::state::channel::CURRENT.gateway;

/// 工具标识：官方单色 logo，或多色图片（SVG / PNG）。
#[derive(Clone, Copy)]
pub enum Mark {
    Svg(&'static [u8]),
    /// [浅色, 深色]，两种模式同一张图就填两遍。
    Image([&'static [u8]; 2]),
}

pub struct AppSpec {
    pub name: &'static str,
    /// 勾选这一项要配置的工具。「Claude」一项同时配置 Claude Code 和 Claude Desktop。
    pub tools: &'static [Tool],
    /// 旧版本偏好里记过的名称，记录里有任一个就算勾选了这一项。
    pub aliases: &'static [&'static str],
    pub mark: Mark,
    /// 官方品牌色 [浅色, 深色]
    pub brand: [u32; 2],
}

/// 顺序、名称和品牌色按设计稿 simple-v3.html：Claude Code 和 Claude Desktop 合成一个「Claude」。
pub static APPS: &[AppSpec] = &[
    AppSpec {
        name: "Claude",
        tools: &[Tool::Claude, Tool::Desktop],
        aliases: &["Claude Code", "Claude Desktop"],
        mark: Mark::Svg(icons::MARK_CLAUDE),
        brand: [0xd97757, 0xd97757],
    },
    AppSpec {
        name: "Codex",
        tools: &[Tool::Codex],
        aliases: &[],
        mark: Mark::Svg(icons::MARK_OPENAI),
        brand: [0x000000, 0xffffff],
    },
    AppSpec {
        name: "Gemini CLI",
        tools: &[Tool::Gemini],
        aliases: &[],
        mark: Mark::Image([icons::MARK_GEMINI; 2]),
        brand: [0x1a73e8, 0x8ab4f8],
    },
    AppSpec {
        name: "OpenCode",
        tools: &[Tool::Coexist(CoexistTool::Opencode)],
        aliases: &[],
        mark: Mark::Image(icons::MARK_OPENCODE),
        brand: [0x000000, 0xffffff],
    },
    AppSpec {
        name: "OpenClaw",
        tools: &[Tool::Coexist(CoexistTool::Openclaw)],
        aliases: &[],
        mark: Mark::Image([icons::MARK_OPENCLAW; 2]),
        brand: [0xff4d4d, 0xff4d4d],
    },
    AppSpec {
        name: "Hermes",
        tools: &[Tool::Coexist(CoexistTool::Hermes)],
        aliases: &[],
        mark: Mark::Image(icons::MARK_HERMES),
        brand: [0x000000, 0xffffff],
    },
    AppSpec {
        name: "PI",
        tools: &[Tool::Coexist(CoexistTool::Pi)],
        aliases: &[],
        mark: Mark::Image([icons::MARK_PI; 2]),
        brand: [0x000000, 0xffffff],
    },
    AppSpec {
        // 全称 DeepSeek Harness 第三行排不下，界面上写 DeepSeek
        name: "DeepSeek",
        tools: &[Tool::Coexist(CoexistTool::Dsh)],
        aliases: &["DeepSeek Harness"],
        mark: Mark::Image([icons::MARK_DEEPSEEK; 2]),
        brand: [0x4d6bfe, 0x4d6bfe],
    },
    AppSpec {
        name: "WorkBuddy",
        tools: &[Tool::Coexist(CoexistTool::WorkBuddy)],
        aliases: &[],
        mark: Mark::Image([icons::MARK_WORKBUDDY; 2]),
        brand: [0x01c886, 0x01c886],
    },
];

impl AppSpec {
    /// 工具在界面上的名称（「Claude」一项里分别写 Claude Code / Claude Desktop）。
    pub fn tool_name(&self, tool: Tool) -> &'static str {
        match tool {
            Tool::Claude if self.tools.len() > 1 => "Claude Code",
            Tool::Desktop => "Claude Desktop",
            _ => self.name,
        }
    }
}

/// 没有偏好记录时默认勾选「Claude」和「Codex」（设计稿：默认勾最常用的两个，工具多了不再全选）。
pub fn default_selection() -> Vec<bool> {
    APPS.iter()
        .map(|a| matches!(a.tools[0], Tool::Claude | Tool::Codex))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_match_core_names() {
        assert_eq!(APPS.len(), 9);
        for a in APPS {
            if let [Tool::Coexist(t)] = a.tools {
                // 设计稿写作 PI，core 里是 pi；DeepSeek Harness 界面上简写为 DeepSeek
                let core = t.display_name().to_ascii_lowercase();
                assert!(core.starts_with(&a.name.to_ascii_lowercase()), "{}", a.name);
            }
        }
        let on: Vec<&str> = APPS
            .iter()
            .zip(default_selection())
            .filter(|(_, s)| *s)
            .map(|(a, _)| a.name)
            .collect();
        assert_eq!(on, ["Claude", "Codex"]);
        assert_eq!(APPS[0].tools, [Tool::Claude, Tool::Desktop]);
        assert_eq!(APPS[0].tool_name(Tool::Claude), "Claude Code");
        assert_eq!(APPS[0].tool_name(Tool::Desktop), "Claude Desktop");
        assert_eq!(APPS[1].tool_name(Tool::Codex), "Codex");
    }

    #[test]
    fn default_gateway_follows_channel() {
        assert_eq!(GW_DEFAULT, crate::state::channel::CURRENT.gateway);
        assert_ne!(GW_DEFAULT, opentoken_core::models::DEFAULT_BASE_URL);
        for t in APPS.iter().flat_map(|a| a.tools) {
            let want = match t {
                Tool::Claude | Tool::Desktop | Tool::Gemini => GW_DEFAULT.to_string(),
                _ => format!("{GW_DEFAULT}/v1"),
            };
            assert_eq!(t.endpoint(GW_DEFAULT), want, "{t:?}");
        }
    }
}
