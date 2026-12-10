//! 渠道包：编译时用环境变量 `OT_SWITCH_CHANNEL` 选渠道（dktoken / opentoken / xiaozhang），
//! 不设时是 opentoken。渠道名写错直接编译失败，免得打出默认地址不对的包。渠道列表见 `src/state/channel.rs`。

const CHANNELS: &[&str] = &["dktoken", "opentoken", "xiaozhang"];

fn main() {
    println!("cargo:rerun-if-env-changed=OT_SWITCH_CHANNEL");
    let channel = std::env::var("OT_SWITCH_CHANNEL").unwrap_or_default();
    let channel = channel.trim();
    let channel = if channel.is_empty() { "opentoken" } else { channel };
    if !CHANNELS.contains(&channel) {
        panic!("OT_SWITCH_CHANNEL={channel:?} 不是已知渠道，可选：{}", CHANNELS.join(" / "));
    }
    println!("cargo:rustc-env=OT_SWITCH_CHANNEL={channel}");
}
