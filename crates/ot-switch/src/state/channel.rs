//! 渠道：同一份代码打成几个渠道包，区别只是默认网关地址。编译时用环境变量 `OT_SWITCH_CHANNEL`
//! 选渠道（`build.rs` 校验，不设时是 opentoken），打包见 `scripts/package-macos.sh --channel`。

/// 一个渠道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// 渠道名，也是安装包文件名里的渠道标识。
    pub id: &'static str,
    /// 默认网关地址。
    pub gateway: &'static str,
}

/// 全部渠道；和 `build.rs` 的 `CHANNELS` 一致。
pub const CHANNELS: &[Channel] = &[
    Channel { id: "dktoken", gateway: "https://dktoken.ctclouds.com" },
    Channel { id: "opentoken", gateway: "https://cn2.gw.opentoken.io" },
    Channel { id: "xiaozhang", gateway: "https://token.xiaozhang.ai" },
];

/// 本包的渠道（编译时决定）。
pub const CURRENT: Channel = by_id(env!("OT_SWITCH_CHANNEL"));

const fn by_id(id: &str) -> Channel {
    let mut i = 0;
    while i < CHANNELS.len() {
        if eq(CHANNELS[i].id.as_bytes(), id.as_bytes()) {
            return CHANNELS[i];
        }
        i += 1;
    }
    panic!("未知渠道");
}

const fn eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels() {
        assert_eq!(by_id("dktoken").gateway, "https://dktoken.ctclouds.com");
        assert_eq!(by_id("opentoken").gateway, "https://cn2.gw.opentoken.io");
        assert_eq!(by_id("xiaozhang").gateway, "https://token.xiaozhang.ai");
        assert!(CHANNELS.iter().any(|c| c == &CURRENT));
        for c in CHANNELS {
            assert!(c.gateway.starts_with("https://") && !c.gateway.ends_with('/'), "{c:?}");
        }
    }
}
