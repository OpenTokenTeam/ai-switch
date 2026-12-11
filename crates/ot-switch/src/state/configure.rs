//! 一键配置：调用 opentoken-core 的保存服务，和 CLI `opentoken <tool> -k <key>` 走同一条路，
//! 保存后按 CLI 的规则发一次测试请求，再把保存报告整理成界面要显示的内容。
//!
//! 界面分两步显示：[`write`]（配置中：拉模型列表、写入配置、同步 CC Switch）
//! → [`check`]（测试中：用这个工具写好的配置发一次真实测试请求，各工具分别测，Codex 这类会久一些）。
//!
//! 这里不依赖 GPUI。core 的保存流程里有同步文件 IO（Codex 还会起子进程），
//! 所以每个工具在 tokio 的阻塞线程上跑，见 [`crate::runtime::Tokio::run`]。

use std::path::{Path, PathBuf};

use opentoken_core::ccswitch::{SyncResult, SyncStatus};
use opentoken_core::clients::{claude, codex, desktop, dsh, gemini};
use opentoken_core::fetch_models::AuthScheme;
use opentoken_core::clients::MODELS_OCCUPIED;
use opentoken_core::services::coexist::{CoexistPatch, CoexistSaveReport, CoexistTool};
use opentoken_core::services::{self, ModelSync, SwitchOutcome, SyncOptions};
use opentoken_core::test_connection::{
    TestResult, test_anthropic, test_gemini, test_openai, test_openai_responses,
};
use opentoken_core::{Context, Error};
use tokio::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Claude,
    Desktop,
    Codex,
    Gemini,
    Coexist(CoexistTool),
}

impl Tool {
    /// 网关 → 该工具的接口地址：Claude Code / Desktop / Gemini CLI 用网关本身
    /// （它们自己拼 /v1/messages、/v1beta），其它工具走 OpenAI 兼容的 /v1。
    /// 用户输入先经 [`gateway_base`] 整理，界面上仍显示用户原样输入的地址。
    pub fn endpoint(self, gw: &str) -> String {
        let gw = gateway_base(gw);
        match self {
            Tool::Claude | Tool::Desktop | Tool::Gemini => gw,
            _ => format!("{gw}/v1"),
        }
    }
}

/// 把用户输入的网关整理成网关根地址：没写协议的补 `https://`，去掉首尾空白、末尾的 `/`、路径里重复的 `/`，
/// 以及末尾的 `/v1`（别的平台常让人填 `…/v1`）。例：`https://x.io//v1/` → `https://x.io`。
/// 其它路径（如 `/anthropic`）保留。写进各工具配置和 CC Switch 的都是整理后的地址。
pub fn gateway_base(gw: &str) -> String {
    let gw = gw.trim();
    // 没写 http(s):// 的按 https 处理（界面不再提示格式）
    let (scheme, rest) = gw.split_once("://").unwrap_or(("https", gw));
    let rest = rest.trim_start_matches('/');
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    while segs.last().is_some_and(|s| s.eq_ignore_ascii_case("v1")) {
        segs.pop();
    }
    let mut out = format!("{scheme}://{host}");
    for s in segs {
        out.push('/');
        out.push_str(s);
    }
    out
}

/// 对应 CLI 的 --overwrite / --no-switch / --no-ccswitch。
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Options {
    pub overwrite: bool,
    pub no_switch: bool,
    pub no_ccswitch: bool,
}

impl Options {
    fn sync(self) -> SyncOptions {
        SyncOptions {
            ccswitch: !self.no_ccswitch,
            switch_provider: self.no_switch.then_some(false),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub key: String,
    /// 网关地址，按工具换算成接口地址后写入（相当于 CLI 的 -u）。界面总是给出（默认 cn2）；
    /// None 和 CLI 不带 -u 一样（已有地址保持不变，没有时用 core 的默认节点），只在对比测试里用。
    pub gateway: Option<String>,
    pub opts: Options,
    /// None：当前用户目录。测试和对比时指向临时目录。
    pub home: Option<PathBuf>,
}

impl Request {
    pub fn context(&self) -> Result<Context, String> {
        match &self.home {
            Some(h) => Ok(Context::new(h, self.opts.overwrite)),
            None => Context::system(self.opts.overwrite).map_err(|e| e.to_string()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Ok,
    Skip,
    Warn,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub level: Level,
    pub text: String,
}

impl Check {
    fn new(level: Level, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
        }
    }
}

/// 失败的类型，决定失败浮层里的原因和处理建议（设计稿 `FAIL_WHY`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FailKind {
    /// HTTP 401 / 403
    Auth,
    Timeout,
    /// 域名解析失败
    Dns,
    /// 连接被拒绝、网络不可达、连接被中断
    Unreachable,
    Tls,
    /// 测试请求 404，且网关说的是模型不存在
    Model,
    /// 404：接口地址不对
    NotFound,
    /// HTTP 429
    Quota,
    /// HTTP 5xx
    Server,
    /// 写入配置失败
    Write,
    Other,
}

/// 一个工具配置失败的原因：浮层里写「why `code`」，下一行写 fix。
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: FailKind,
    /// 简短的技术标识，如 `HTTP 401`、`超时 30s`；写入失败时是原始错误。可以为空。
    pub code: String,
    pub why: String,
    pub fix: String,
}

impl Failure {
    fn new(kind: FailKind, code: impl Into<String>, why: impl Into<String>, fix: &str) -> Self {
        Self {
            kind,
            code: code.into(),
            why: why.into(),
            fix: fix.into(),
        }
    }

    /// 写入配置出错（core 返回的错误原样放在 code 里）。
    pub fn write(error: &str) -> Self {
        Self::new(
            FailKind::Write,
            error.trim(),
            "写入配置失败",
            "检查配置文件的格式和读写权限，修复后重试",
        )
    }

    /// WorkBuddy 一个模型都写不进去：core 的错误形如「模型已被 WorkBuddy 里其他配置占用：<占用者>。<处理建议>」。
    pub fn occupied(error: &str) -> Option<Self> {
        let rest = error.trim().strip_prefix(MODELS_OCCUPIED)?.trim_start_matches('：');
        let (who, fix) = rest.split_once('。').unwrap_or((rest, ""));
        let fix = if fix.is_empty() { "删除占用这些模型的配置后重试" } else { fix };
        Some(Self::new(FailKind::Write, "", format!("{MODELS_OCCUPIED}：{who}"), fix))
    }

    /// 把 core / reqwest 的原始错误归类，换成设计稿的原因 + 处理建议。
    /// 输入形如 `HTTP 401 — Invalid API key`、`请求超时（30秒）`、`Connection refused (os error 61)`。
    pub fn classify(raw: &str) -> Self {
        use FailKind::*;
        let raw = raw.trim();
        let low = raw.to_ascii_lowercase();
        let has = |ks: &[&str]| ks.iter().any(|k| low.contains(k));
        let check_net = "检查网关地址和网络，稍后重试";
        for code in ["401", "403"] {
            if low.contains(&format!("http {code}")) {
                return Self::new(
                    Auth,
                    format!("HTTP {code}"),
                    "API Key 无效或已过期",
                    "检查 Key 是否复制完整，或在控制台重新生成",
                );
            }
        }
        if raw.contains("超时") || has(&["timed out", "timeout"]) {
            let secs: String = raw.chars().filter(char::is_ascii_digit).collect();
            let code = if secs.is_empty() {
                "超时".to_string()
            } else {
                format!("超时 {secs}s")
            };
            return Self::new(Timeout, code, "网关没有响应", check_net);
        }
        if has(&["failed to lookup address", "dns error", "name or service not known", "nodename nor servname"]) {
            return Self::new(
                Dns,
                "DNS",
                "无法解析网关地址",
                "检查网关地址拼写，或确认已连上公司网络",
            );
        }
        let unreachable = [
            (&["connection refused", "os error 61", "os error 111", "os error 10061"][..], "连接被拒绝"),
            (&["network is unreachable", "no route to host", "os error 51", "os error 65"][..], "网络不可达"),
            (&["connection reset", "broken pipe", "unexpected eof"][..], "连接被中断"),
        ];
        for (ks, code) in unreachable {
            if has(ks) {
                return Self::new(Unreachable, code, "无法连接网关", check_net);
            }
        }
        if has(&["certificate", "tls handshake", "invalid peer"]) {
            return Self::new(
                Tls,
                "TLS",
                "HTTPS 证书校验失败",
                "确认网关地址正确，或检查网络是否拦截了 HTTPS",
            );
        }
        if let Some(rest) = raw.strip_prefix("HTTP ") {
            let code: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let label = format!("HTTP {code}");
            // 网关的说明（去掉 core 附带的「(url)」，地址里的 /models 不算）
            let detail = rest[code.len()..].split('(').next().unwrap_or("").to_ascii_lowercase();
            match code.as_str() {
                "404" if detail.contains("model") => {
                    return Self::new(
                        Model,
                        label,
                        "网关上没有这个工具默认用的模型",
                        "在网关开通对应模型，或换一个模型",
                    );
                }
                "404" => {
                    return Self::new(NotFound, label, "网关上找不到这个接口", "检查网关地址是否正确");
                }
                "429" => {
                    return Self::new(
                        Quota,
                        label,
                        "请求过多或额度不足",
                        "稍后重试，或在控制台检查额度",
                    );
                }
                c if c.starts_with('5') => {
                    return Self::new(Server, label, "网关服务暂时不可用", "稍后重试");
                }
                _ => {}
            }
        }
        Self::new(Other, "", humanize(raw), "检查 API Key 和网关地址后重试")
    }

    /// 按工具调整说法：DeepSeek Harness 没有默认模型，测的是 core 选出的 DeepSeek 模型。
    pub fn for_tool(mut self, tool: Tool) -> Self {
        if tool == Tool::Coexist(CoexistTool::Dsh) && self.kind == FailKind::Model {
            self.why = "网关上没有测试用的 DeepSeek 模型".into();
            self.fix = "在网关开通 DeepSeek 模型后重试".into();
        }
        self
    }

    /// 一行写原因：`why code`（测试里对比文字用）。
    #[cfg(test)]
    pub fn line(&self) -> String {
        if self.code.is_empty() {
            self.why.clone()
        } else {
            format!("{} {}", self.why, self.code)
        }
    }

    /// Key 或网关的问题（不是写入失败），全部失败时提示检查 Key 和网关。
    pub fn is_connection(&self) -> bool {
        self.kind != FailKind::Write
    }
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub models: Check,
    pub ccswitch: Check,
    pub switch: Check,
    /// 写入的主配置文件；没写（测试就失败了、写入失败）时为 None。
    pub file: Option<PathBuf>,
    /// 测试、写入或保存后的连接测试失败的原因；None 表示配置成功。
    pub fail: Option<Failure>,
    /// 成功时附在悬停说明后面的说明（WorkBuddy 接管了其它供应商的模型）。
    /// 跳过的同名模型不写：写进去了其它模型就和其它工具一样只显示配置成功。
    pub notes: Vec<String>,
}

impl Outcome {
    /// 没走到测试就失败了（写入失败），没有结果文件。
    pub fn test_failed(fail: Failure) -> Self {
        let skip = || Check::new(Level::Skip, "");
        Self {
            models: skip(),
            ccswitch: skip(),
            switch: skip(),
            file: None,
            fail: Some(fail),
            notes: vec![],
        }
    }

    /// 保存失败。
    pub fn failed(error: String) -> Self {
        Self::test_failed(Failure::write(&error))
    }

    pub fn ok(&self) -> bool {
        self.fail.is_none()
    }

    /// 配置成功但要提醒的地方（模型列表 / CC Switch / 切换有问题），附在成功的悬停说明后面。
    pub fn notices(&self) -> Vec<String> {
        [
            ("模型列表", &self.models),
            ("CC Switch", &self.ccswitch),
            ("当前配置", &self.switch),
        ]
        .into_iter()
        .filter(|(_, c)| c.level >= Level::Warn)
        .map(|(k, c)| format!("{k}：{}", c.text))
        .chain(self.notes.iter().cloned())
        .collect()
    }
}

/// 状态图标的悬停说明（设计稿 `ST_TXT`）。
pub const ST_TEST: &str = "测试中";
pub const ST_OK: &str = "配置成功";
pub const ST_FAIL: &str = "连接测试失败，请检查 API Key 和网关地址";

/// 路径里的用户目录写成 `~`。
pub fn tilde(p: &Path, home: Option<&Path>) -> String {
    let home = home.map(Path::to_path_buf).or_else(dirs::home_dir);
    match home.as_deref().and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// 截图和交互测试用的假结果，不碰网络和文件。
#[cfg(feature = "screenshot")]
impl Outcome {
    pub fn demo(tool: Tool) -> Self {
        let ok = |t: &str| Check::new(Level::Ok, t);
        let file = match tool {
            Tool::Claude => "~/.claude/settings.json",
            Tool::Desktop => "~/Library/Application Support/Claude-3p/configLibrary",
            Tool::Codex => "~/.codex/config.toml",
            Tool::Gemini => "~/.gemini/settings.json",
            Tool::Coexist(CoexistTool::Opencode) => "~/.config/opencode/opencode.json",
            Tool::Coexist(CoexistTool::Openclaw) => "~/.openclaw/openclaw.json",
            Tool::Coexist(CoexistTool::Hermes) => "~/.hermes/config.yaml",
            Tool::Coexist(CoexistTool::Dsh) => "~/.dsh/profiles/desktop/cordis.patch.yml",
            Tool::Coexist(CoexistTool::WorkBuddy) => "~/.workbuddy/models.json",
            Tool::Coexist(_) => "~/.pi/agent/models.json",
        };
        Self {
            models: ok("已写入 12 个模型"),
            ccswitch: ok("已同步供应商 AI Switch"),
            switch: ok("已切换到 AI Switch"),
            file: Some(file.into()),
            fail: None,
            notes: vec![],
        }
    }
}

/// Claude Code、Desktop、Codex、Gemini CLI 切换时会读-改-写 CC Switch 的 settings.json（各自的当前供应商指针），
/// 并行会互相覆盖，所以这几个工具在需要切换时串行；其它步骤都并行。
static SWITCH_LOCK: Mutex<()> = Mutex::const_new(());

/// 配置中写好、等着测试的工具。
#[derive(Clone, Debug)]
pub struct Written {
    tool: Tool,
    ctx: Context,
    saved: Saved,
}

impl Written {
    #[cfg(any(test, feature = "screenshot"))]
    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// 截图和交互测试用：假装已写好。
    #[cfg(feature = "screenshot")]
    pub fn demo(tool: Tool) -> Self {
        let o = Outcome::demo(tool);
        Self {
            tool,
            ctx: Context::new(std::env::temp_dir(), false),
            saved: Saved {
                models: o.models,
                ccswitch: o.ccswitch,
                switch: o.switch,
                file: o.file.unwrap_or_default(),
                models_err: None,
                notes: vec![],
            },
        }
    }
}

/// 配置中：写入配置（拉网关模型列表、写配置文件、同步 / 切换 CC Switch）。
/// 写入前的检查：用填的请求地址和 Key 请求一次网关的模型列表。所有工具共用同一个网关和 Key，
/// 地址不对、连不上、Key 无效时一个工具都不写，免得把错误的配置写进去；通过了再逐个写入、测试。
/// 某个模型慢或不可用属于测试阶段的问题，不在这里拦。
pub async fn preflight(req: Request) -> Result<(), Failure> {
    let Some(gw) = req.gateway.as_deref() else { return Ok(()) };
    let base = gateway_base(gw);
    if !(base.starts_with("https://") || base.starts_with("http://"))
        || reqwest::Url::parse(&base).ok().and_then(|u| u.host_str().map(str::to_string)).is_none_or(|h| h.is_empty())
    {
        return Err(not_gateway("格式不对"));
    }
    let r = opentoken_core::services::coexist::fetch_models(&Tool::Codex.endpoint(gw), &req.key).await;
    if r.has_models() {
        return Ok(());
    }
    Err(preflight_failure(r.error_text()))
}

fn not_gateway(code: &str) -> Failure {
    Failure::new(FailKind::NotFound, code, "请求地址不是可用的网关地址", "检查请求地址是否填错，或点「恢复默认」")
}

/// 拉模型列表失败的原因：Key、网络、证书等按 [`Failure::classify`]；
/// 地址能连上但不是网关（404、返回网页、没有模型列表）时说清楚是地址不对。
pub fn preflight_failure(raw: &str) -> Failure {
    let f = Failure::classify(raw);
    match f.kind {
        FailKind::NotFound => not_gateway(&f.code),
        FailKind::Other if raw.contains("模型列表") => not_gateway(""),
        _ => f,
    }
}

pub async fn write(tool: Tool, req: Request) -> Result<Written, Failure> {
    let ctx = req.context().map_err(|e| Failure::write(&e))?;
    let sync = req.opts.sync();
    let url = req.gateway.as_deref().map(|g| tool.endpoint(g));
    let guard = match tool {
        Tool::Claude | Tool::Desktop | Tool::Codex | Tool::Gemini if sync.ccswitch && !req.opts.no_switch => {
            Some(SWITCH_LOCK.lock().await)
        }
        _ => None,
    };
    let saved = save(tool, &ctx, &req.key, url.as_deref(), sync).await;
    drop(guard);
    match saved {
        Ok(saved) => Ok(Written { tool, ctx, saved }),
        Err(e) => Err(Failure::occupied(&e.to_string()).unwrap_or_else(|| Failure::write(&e.to_string()))),
    }
}

/// 测试中：用这个工具写好的配置（它自己的接口、鉴权和默认模型）发一次测试请求。
pub async fn check(w: Written) -> Outcome {
    let Written { tool, ctx, saved } = w;
    // 拉不到模型列表时有的工具选不出默认模型、没法测试，这时的原因是拉列表失败的原因
    let fail = match probe(tool, &ctx).await {
        Err(f) if f.kind == FailKind::Write => saved.models_err.as_deref().map(Failure::classify).or(Some(f)),
        r => r.err(),
    };
    Outcome {
        models: saved.models,
        ccswitch: saved.ccswitch,
        switch: saved.switch,
        file: Some(saved.file),
        fail: fail.map(|f| f.for_tool(tool)),
        notes: saved.notes,
    }
}

/// 一次走完：配置 → 测试（对比测试用）。
#[cfg(test)]
pub async fn configure(tool: Tool, req: Request) -> Outcome {
    match write(tool, req).await {
        Ok(w) => check(w).await,
        Err(f) => Outcome::test_failed(f),
    }
}

#[derive(Clone, Debug)]
struct Saved {
    models: Check,
    ccswitch: Check,
    switch: Check,
    /// 主配置文件
    file: PathBuf,
    /// 拉模型列表失败的原始错误
    models_err: Option<String>,
    notes: Vec<String>,
}

fn no_patch() -> Error {
    Error::msg("没有可写入的内容")
}

/// 与 CLI 各工具的 quick_set 相同：quick_patch → save，未指定模型。
async fn save(
    tool: Tool,
    ctx: &Context,
    key: &str,
    url: Option<&str>,
    sync: SyncOptions,
) -> opentoken_core::Result<Saved> {
    Ok(match tool {
        Tool::Claude => {
            let patch =
                services::claude::quick_patch(ctx, Some(key), url, None)?.ok_or_else(no_patch)?;
            let r = services::claude::save(ctx, &patch, false, sync).await?;
            Saved {
                models: models_check(&r.models, "个模型到 /model 选择器", "已跳过"),
                ccswitch: ccswitch_check(r.ccswitch.as_ref()),
                switch: switch_check(r.switch.as_ref(), ""),
                file: r.settings_path,
                models_err: models_err(&r.models),
                notes: vec![],
            }
        }
        Tool::Desktop => {
            let patch =
                services::desktop::quick_patch(ctx, Some(key), url, None)?.ok_or_else(no_patch)?;
            let r = services::desktop::save(ctx, &patch, false, sync).await?;
            Saved {
                models: models_check(
                    &r.models,
                    "个 Claude 模型到 Desktop 选择器",
                    "已保留现有模型列表",
                ),
                ccswitch: ccswitch_check(r.ccswitch.as_ref()),
                switch: switch_check(r.switch.as_ref(), "Desktop "),
                file: desktop::config_library_path(ctx),
                models_err: models_err(&r.models),
                notes: vec![],
            }
        }
        Tool::Codex => {
            let patch =
                services::codex::quick_patch(ctx, Some(key), url, None)?.ok_or_else(no_patch)?;
            let r = services::codex::save(ctx, &patch, false, sync).await?;
            Saved {
                models: models_check(&r.models, "个 responses 模型", "已保留现有模型列表"),
                ccswitch: ccswitch_check(r.ccswitch.as_ref()),
                switch: switch_check(r.switch.as_ref(), ""),
                file: r.paths.config_path,
                models_err: models_err(&r.models),
                notes: vec![],
            }
        }
        Tool::Gemini => {
            let patch =
                services::gemini::quick_patch(Some(key), url, None).ok_or_else(no_patch)?;
            let r = services::gemini::save(ctx, &patch, sync).await?;
            Saved {
                // Gemini CLI 没有模型列表配置，拉到的模型只用来选默认模型
                models: match &r.models {
                    ModelSync::Written { count, .. } => {
                        Check::new(Level::Ok, format!("网关有 {count} 个 Gemini 模型，已选默认模型"))
                    }
                    m => models_check(m, "", "已使用已保存或内置的默认模型"),
                },
                ccswitch: ccswitch_check(r.ccswitch.as_ref()),
                switch: switch_check(r.switch.as_ref(), "Gemini "),
                file: r.config_dir.join("settings.json"),
                models_err: models_err(&r.models),
                notes: vec![],
            }
        }
        Tool::Coexist(t) => {
            let patch = CoexistPatch {
                api_key: Some(key.to_string()),
                base_url: url.map(String::from),
                model: None,
            };
            let r = services::coexist::save(ctx, t, &patch, None, sync).await?;
            let switch = if r.switched {
                Check::new(Level::Ok, "已切换到 AI Switch")
            } else if matches!(t, CoexistTool::Dsh | CoexistTool::WorkBuddy) {
                Check::new(Level::Skip, "未切换")
            } else {
                Check::new(Level::Skip, "未切换（保持原默认模型）")
            };
            // DeepSeek Harness 写 web、desktop 等几个 profile，界面上写桌面端那份
            let file = match t {
                CoexistTool::Dsh => Some(dsh::profile_path(ctx, "desktop")),
                _ => r.paths.first().cloned(),
            };
            Saved {
                models: models_check(&r.models, "个模型", "已保留现有模型列表"),
                ccswitch: ccswitch_check(r.ccswitch.as_ref()),
                switch,
                file: file.unwrap_or_default(),
                models_err: models_err(&r.models),
                notes: taken_over_notes(&r),
            }
        }
    })
}

/// WorkBuddy 接管了 CC Switch 其它供应商的模型时说一声（改了用户在 CC Switch 里的供应商）。
fn taken_over_notes(r: &CoexistSaveReport) -> Vec<String> {
    r.conflicts
        .taken_over
        .iter()
        .map(|p| {
            let deleted = r.released.iter().any(|x| x.name == p.name && x.deleted);
            let tail = if deleted { "，该供应商已删除" } else { "" };
            format!("已接管 CC Switch 的供应商 {} 的 {} 个模型{tail}", p.name, p.models.len())
        })
        .collect()
}

fn models_err(m: &ModelSync) -> Option<String> {
    match m {
        ModelSync::Failed { error } => Some(error.clone()),
        _ => None,
    }
}

/// 文案与 CLI 的 print_report 一致。
fn models_check(m: &ModelSync, written: &str, failed: &str) -> Check {
    match m {
        ModelSync::Written { count, .. } => Check::new(Level::Ok, format!("已写入 {count} {written}")),
        ModelSync::Failed { error } => {
            Check::new(Level::Warn, format!("无法拉取：{}，{failed}", humanize(error)))
        }
        ModelSync::Skipped => Check::new(Level::Skip, "未拉取（缺少 Key 或地址）"),
    }
}

/// 把 core / reqwest 的原始错误换成用户看得懂的说法；认不出的原样返回。
/// 输入形如 `HTTP 401 — Invalid API key`、`Connection refused (os error 61)`。
pub fn humanize(raw: &str) -> String {
    let raw = raw.trim();
    let low = raw.to_ascii_lowercase();
    // core 自己的中文说明里也可能带状态码，如「API Key 无效或无权访问模型列表（HTTP 401）」
    for code in ["401", "403"] {
        if low.contains(&format!("http {code}")) {
            return format!("API Key 无效（HTTP {code}）");
        }
    }
    if let Some(rest) = raw.strip_prefix("HTTP ") {
        let code: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let detail = rest[code.len()..]
            .trim_start_matches([' ', '—', '-'])
            // 去掉 core 附带的「(url)」
            .split('(')
            .next()
            .unwrap_or("")
            .trim();
        let tail = |s: &str| {
            if detail.is_empty() {
                format!("{s}（HTTP {code}）")
            } else {
                format!("{s}（HTTP {code}：{detail}）")
            }
        };
        return match code.as_str() {
            "404" => tail("接口不存在，请检查网关地址"),
            "429" => tail("请求过多或额度不足，请稍后再试"),
            c if c.starts_with('5') => tail("网关服务暂时不可用"),
            _ => raw.to_string(),
        };
    }
    let has = |ks: &[&str]| ks.iter().any(|k| low.contains(k));
    if has(&["connection refused", "os error 61", "os error 111", "os error 10061"]) {
        "无法连接网关（连接被拒绝），请检查网关地址".into()
    } else if has(&["failed to lookup address", "dns error", "name or service not known", "nodename nor servname"]) {
        "无法解析网关域名，请检查网关地址和网络".into()
    } else if has(&["network is unreachable", "no route to host", "os error 51", "os error 65"]) {
        "网络不可达，请检查网络连接".into()
    } else if has(&["connection reset", "broken pipe", "unexpected eof"]) {
        "连接被网关中断，请稍后再试".into()
    } else if has(&["certificate", "tls handshake", "invalid peer"]) {
        format!("HTTPS 证书校验失败：{raw}")
    } else {
        raw.to_string()
    }
}

/// 对应 CLI 的 print_ccswitch。
fn ccswitch_check(r: Option<&SyncResult>) -> Check {
    let Some(r) = r else {
        return Check::new(Level::Skip, "未同步（已选择不同步 CC Switch）");
    };
    let reason = r.reason.clone().unwrap_or_default();
    let mut c = match r.status {
        SyncStatus::Updated | SyncStatus::Unchanged | SyncStatus::Switched => {
            let action = if r.created.is_empty() {
                "已同步"
            } else {
                "已新增"
            };
            Check::new(Level::Ok, format!("{action}供应商 {}", r.updated.join("、")))
        }
        SyncStatus::Error => Check::new(Level::Warn, reason),
        SyncStatus::Skipped => Check::new(Level::Skip, reason),
    };
    if !r.warnings.is_empty() {
        c.level = c.level.max(Level::Warn);
        c.text = format!("{}；{}", c.text, r.warnings.join("；"));
    }
    c
}

/// 对应 CLI 的 print_switch。
fn switch_check(s: Option<&SwitchOutcome>, label: &str) -> Check {
    let Some(s) = s else {
        return Check::new(Level::Skip, "未切换（已选择不切换）");
    };
    let name = s.provider_name.as_deref().unwrap_or("");
    if s.switched && !s.via_ccswitch {
        Check::new(Level::Ok, format!("已切换到 {name}"))
    } else if s.switched {
        Check::new(Level::Ok, format!("CC Switch 已切换到 {label}供应商 {name}"))
    } else {
        Check::new(
            Level::Warn,
            s.reason.clone().unwrap_or_else(|| "切换失败".into()),
        )
    }
}

/// 测试请求的结果：成功返回测试的模型。
type Probe = Result<String, Failure>;

fn to_probe(label: String, r: TestResult) -> Probe {
    if r.ok {
        Ok(label)
    } else {
        Err(Failure::classify(r.error.as_deref().unwrap_or("未知错误")))
    }
}

/// 写完读回来的配置不完整（缺 Key、地址或模型），没法发测试请求。
fn not_ready(text: impl Into<String>) -> Probe {
    Err(Failure::new(
        FailKind::Write,
        text.into(),
        "写入后的配置不完整",
        "重新配置一次；仍然失败请检查配置文件",
    ))
}

/// 保存后的连接测试：每个工具只测默认模型（Claude Code 是 ANTHROPIC_MODEL），发一次请求；
/// Gemini CLI 走 Gemini 原生接口。DeepSeek Harness 没有默认模型，测 core 选出的模型
/// （网关标价最贵的 DeepSeek 模型，排在模型列表第一个）。
async fn probe(tool: Tool, ctx: &Context) -> Probe {
    match tool {
        Tool::Claude => {
            let config = match claude::get_current_config(ctx) {
                Ok(c) => c,
                Err(e) => return not_ready(e.to_string()),
            };
            if config.api_key.is_empty() {
                return not_ready("请先配置 API Key");
            }
            if config.base_url.is_empty() {
                return not_ready("请先配置 Base URL");
            }
            if config.model.is_empty() {
                return not_ready("请先配置模型");
            }
            let r = test_anthropic(&config.base_url, &config.api_key, &config.model, AuthScheme::XApiKey)
                .await;
            to_probe(config.model, r)
        }
        Tool::Desktop => {
            let config = match desktop::get_current_config(ctx) {
                Ok(c) => c,
                Err(e) => return not_ready(e.to_string()),
            };
            if config.api_key.is_empty() {
                return not_ready("请先配置 API Key");
            }
            if config.base_url.is_empty() {
                return not_ready("请先配置 Base URL");
            }
            if config.model.is_empty() {
                return not_ready("请先配置模型");
            }
            let scheme = if config.auth_scheme == "x-api-key" {
                AuthScheme::XApiKey
            } else {
                AuthScheme::Bearer
            };
            let r = test_anthropic(&config.base_url, &config.api_key, &config.model, scheme).await;
            to_probe(config.model, r)
        }
        Tool::Codex => {
            let config = match codex::get_current_config(ctx) {
                Ok(c) => c,
                Err(e) => return not_ready(e.to_string()),
            };
            if config.api_key.is_empty() {
                return not_ready("请先配置 API Key");
            }
            if config.base_url.is_empty() {
                return not_ready("请先配置 Base URL");
            }
            if config.model.is_empty() {
                return not_ready("请先配置模型");
            }
            let r = test_openai_responses(&config.base_url, &config.api_key, &config.model).await;
            to_probe(config.model, r)
        }
        Tool::Gemini => {
            let config = match gemini::get_current_config(ctx) {
                Ok(c) => c,
                Err(e) => return not_ready(e.to_string()),
            };
            if config.api_key.is_empty() {
                return not_ready("请先配置 API Key");
            }
            if config.model.is_empty() {
                return not_ready("请先配置模型");
            }
            let url = if config.base_url.is_empty() {
                opentoken_core::models::DEFAULT_BASE_URL
            } else {
                &config.base_url
            };
            let r = test_gemini(url, &config.api_key, &config.model).await;
            to_probe(config.model, r)
        }
        Tool::Coexist(t) => {
            let config = t.current(ctx);
            if config.api_key.is_empty() {
                return not_ready("请先配置 API Key");
            }
            if config.model.is_empty() {
                return not_ready("请先配置模型");
            }
            let url = t.effective_base_url(&config);
            let r = test_openai(&url, &config.api_key, &config.model).await;
            to_probe(t.model_label(&config.model), r)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use futures::future::join_all;

    use super::*;
    use crate::state::apps::APPS;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ot-switch-{tag}-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// 所有工具（「Claude」一项拆成 Claude Code 和 Claude Desktop），带界面上的名称。
    fn all_tools() -> Vec<(&'static str, Tool)> {
        APPS.iter()
            .flat_map(|a| a.tools.iter().map(move |&t| (a.tool_name(t), t)))
            .collect()
    }

    /// 和界面一样：每个工具一个阻塞线程，全部并行。
    fn run_all(req: Request) -> Vec<Outcome> {
        let rt = runtime();
        let handles: Vec<_> = all_tools()
            .into_iter()
            .map(|(_, tool)| {
                let (h, req) = (rt.handle().clone(), req.clone());
                rt.spawn_blocking(move || h.block_on(configure(tool, req)))
            })
            .collect();
        rt.block_on(join_all(handles))
            .into_iter()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn classify_maps_to_design_reasons() {
        let c = Failure::classify;
        let auth = c("HTTP 401 — Invalid API key");
        assert_eq!((auth.kind, auth.code.as_str()), (FailKind::Auth, "HTTP 401"));
        assert_eq!(auth.why, "API Key 无效或已过期");
        assert_eq!(auth.fix, "检查 Key 是否复制完整，或在控制台重新生成");
        assert_eq!(c("API Key 无效或无权访问模型列表（HTTP 403）").kind, FailKind::Auth);
        let t = c("请求超时（30秒）");
        assert_eq!((t.kind, t.code.as_str(), t.why.as_str()), (FailKind::Timeout, "超时 30s", "网关没有响应"));
        assert_eq!(c("请求超时").code, "超时");
        let dns = c("dns error: failed to lookup address information");
        assert_eq!((dns.kind, dns.why.as_str()), (FailKind::Dns, "无法解析网关地址"));
        assert_eq!(c("Connection refused (os error 61)").kind, FailKind::Unreachable);
        assert_eq!(c("HTTP 404 — model not found: gpt-x").kind, FailKind::Model);
        assert_eq!(c("HTTP 404 (https://x.io/v1/models)").kind, FailKind::NotFound);
        assert_eq!(c("HTTP 429 — slow down").kind, FailKind::Quota);
        assert_eq!(c("HTTP 502").kind, FailKind::Server);
        let w = Failure::write("_meta.json 格式不合法");
        assert_eq!((w.kind, w.why.as_str()), (FailKind::Write, "写入配置失败"));
        assert_eq!(w.line(), "写入配置失败 _meta.json 格式不合法");
        let o = c("响应中无模型列表");
        assert_eq!((o.kind, o.line()), (FailKind::Other, "响应中无模型列表".to_string()));
    }

    #[test]
    fn tilde_shortens_home() {
        let home = Path::new("/Users/me");
        assert_eq!(tilde(Path::new("/Users/me/.claude/settings.json"), Some(home)), "~/.claude/settings.json");
        assert_eq!(tilde(Path::new("/etc/x"), Some(home)), "/etc/x");
    }

    /// 先写入再测试：写入这一步不发测试请求，测试这一步用写好的配置各自测，网关连不上时是测试失败。
    #[test]
    fn write_then_check_per_tool() {
        let home = temp_home("writecheck");
        let req = Request {
            key: "sk-ot-unit-test-0000".into(),
            gateway: Some("http://127.0.0.1:9".into()),
            opts: Options::default(),
            home: Some(home.clone()),
        };
        let rt = runtime();
        for (name, t) in all_tools() {
            let w = rt.block_on(write(t, req.clone())).unwrap_or_else(|f| panic!("{name}: {f:?}"));
            assert_eq!(w.tool(), t);
            let o = rt.block_on(check(w));
            let f = o.fail.expect(name);
            assert_eq!(f.kind, FailKind::Unreachable, "{name}: {f:?}");
            assert!(o.file.is_some(), "{name}");
        }
        assert!(home.join(".codex/config.toml").is_file());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn humanize_common_errors() {
        assert_eq!(humanize("HTTP 401 — Invalid API key"), "API Key 无效（HTTP 401）");
        assert_eq!(
            humanize("HTTP 404 (https://x.io/v1/models)"),
            "接口不存在，请检查网关地址（HTTP 404）"
        );
        assert_eq!(
            humanize("HTTP 503 — upstream busy"),
            "网关服务暂时不可用（HTTP 503：upstream busy）"
        );
        assert_eq!(
            humanize("Connection refused (os error 61)"),
            "无法连接网关（连接被拒绝），请检查网关地址"
        );
        assert!(humanize("dns error: failed to lookup address information").starts_with("无法解析"));
        assert_eq!(humanize("请求超时（30秒）"), "请求超时（30秒）");
        assert_eq!(humanize("API Key 无效或无权访问模型列表（HTTP 403）"), "API Key 无效（HTTP 403）");
        // 认不出的保持不变
        assert_eq!(humanize("响应中无模型列表"), "响应中无模型列表");
    }

    #[test]
    fn endpoint_per_tool() {
        assert_eq!(Tool::Claude.endpoint("https://x.io/"), "https://x.io");
        assert_eq!(Tool::Codex.endpoint("https://x.io/"), "https://x.io/v1");
        assert_eq!(Tool::Codex.endpoint("https://x.io/v1"), "https://x.io/v1");
        // 用户习惯带的 /v1、多余的 /：Claude / Gemini 去掉 /v1，其它工具只留一个 /v1
        for input in ["https://x.io/v1", "https://x.io/v1/", "https://x.io//", "https://x.io//v1//", " https://x.io/V1 ", "https://x.io/v1/v1"] {
            assert_eq!(Tool::Claude.endpoint(input), "https://x.io", "{input}");
            assert_eq!(Tool::Desktop.endpoint(input), "https://x.io", "{input}");
            assert_eq!(Tool::Gemini.endpoint(input), "https://x.io", "{input}");
            assert_eq!(Tool::Codex.endpoint(input), "https://x.io/v1", "{input}");
            assert_eq!(Tool::Coexist(CoexistTool::Dsh).endpoint(input), "https://x.io/v1", "{input}");
        }
        // 其它路径保留，只整理多余的 /
        assert_eq!(Tool::Claude.endpoint("https://x.io//anthropic/"), "https://x.io/anthropic");
        assert_eq!(Tool::Codex.endpoint("https://x.io/api//v1"), "https://x.io/api/v1");
        assert_eq!(gateway_base("http://127.0.0.1:9/v1/"), "http://127.0.0.1:9");
        assert_eq!(gateway_base("cn2.gw.opentoken.io/v1"), "https://cn2.gw.opentoken.io");
        assert_eq!(Tool::Codex.endpoint(" x.io// "), "https://x.io/v1");
        assert_eq!(
            Tool::Coexist(CoexistTool::Pi).endpoint("http://127.0.0.1:9"),
            "http://127.0.0.1:9/v1"
        );
    }

    /// 写入前的检查：连不上、地址格式不对、不是网关都拦下，Key 被拒说是 Key 的问题。
    #[test]
    fn preflight_rejects_bad_gateway() {
        let rt = runtime();
        let req = |gw: &str| Request {
            key: "sk-ot-unit-test-0000".into(),
            gateway: Some(gw.into()),
            opts: Options::default(),
            home: None,
        };
        let f = rt.block_on(preflight(req("http://127.0.0.1:9"))).unwrap_err();
        assert_eq!(f.kind, FailKind::Unreachable, "{f:?}");
        for bad in ["tps://cn2.gw.opentoken.io", "ftp://x.io", "https://"] {
            let f = rt.block_on(preflight(req(bad))).unwrap_err();
            assert_eq!((f.kind, f.why.as_str()), (FailKind::NotFound, "请求地址不是可用的网关地址"), "{bad}");
        }
        // 原因归类
        assert_eq!(preflight_failure("API Key 无效或无权访问模型列表（HTTP 401）").kind, FailKind::Auth);
        assert_eq!(preflight_failure("HTTP 404 (https://x.io/v1/models)").why, "请求地址不是可用的网关地址");
        assert_eq!(preflight_failure("响应中无模型列表 (https://x.io/v1/models)").why, "请求地址不是可用的网关地址");
        assert_eq!(preflight_failure("HTTP 503 (https://x.io/v1/models)").kind, FailKind::Server);
    }

    /// 真实网关上的写入前检查：`OT_E2E_KEY=<key> cargo test preflight_real -- --ignored --nocapture`。
    #[test]
    #[ignore]
    fn preflight_real() {
        let key = std::env::var("OT_E2E_KEY").expect("OT_E2E_KEY");
        let rt = runtime();
        for (gw, k) in [
            ("https://cn2.gw.opentoken.io", key.as_str()),
            ("https://cn2.gw.opentoken.io//v1/", key.as_str()),
            ("https://cn2.gw.opentoken.io", "sk-ot-wrong-key-0000"),
            ("https://example.com", key.as_str()),
            ("https://no-such-host.opentoken.invalid", key.as_str()),
            ("tps://cn2.gw.opentoken.io", key.as_str()),
        ] {
            let req = Request { key: k.into(), gateway: Some(gw.into()), opts: Options::default(), home: None };
            let t = std::time::Instant::now();
            let r = rt.block_on(preflight(req));
            eprintln!("{gw:42} key={} -> {:?} ({} ms)", if k == key { "ok" } else { "bad" }, r.map_err(|f| f.line()), t.elapsed().as_millis());
        }
    }

    /// 网关不可达：配置照样写入（和 CLI 一样），模型列表和测试给出明确错误，不崩溃。
    #[test]
    fn unreachable_gateway_reports_errors() {
        let home = temp_home("unreachable");
        let outs = run_all(Request {
            key: "sk-ot-unit-test-0000".into(),
            gateway: Some("http://127.0.0.1:9".into()),
            opts: Options::default(),
            home: Some(home.clone()),
        });
        for ((name, _), o) in all_tools().iter().zip(&outs) {
            // 配置照样写入，保存后的连接测试失败
            let f = o.fail.as_ref().expect(name);
            assert_eq!(f.kind, FailKind::Unreachable, "{name}: {f:?}");
            assert!(o.file.as_ref().is_some_and(|p| p.starts_with(&home)), "{name}: {:?}", o.file);
            // 临时目录里没有 CC Switch
            assert!(o.ccswitch.level == Level::Skip, "{name}: {:?}", o.ccswitch);
        }
        assert_eq!(outs[0].file.as_deref(), Some(home.join(".claude/settings.json").as_path()));
        // opentoken-core 0.0.3：新增 + 切换直接写工具正在用的配置，不再生成独立目录
        assert_no_standalone_dirs(&home);
        assert!(home.join(".claude/settings.json").is_file());
        assert!(outs[0].models.text.starts_with("无法拉取"));
        // Claude Code 的默认模型（ANTHROPIC_MODEL）已写入，测试只发这一个模型
        let model = claude::get_current_config(&Context::new(&home, false)).unwrap().model;
        assert!(!model.is_empty());
        // 切换后写的是工具实际在用的那份
        assert!(home.join(".codex/config.toml").is_file());
        assert!(home.join(".gemini/.env").is_file());
        // DeepSeek Harness：写 web、desktop 两个 profile，界面上写 desktop 那份；Key 只在 .credentials.yaml
        let (i, _) = all_tools().into_iter().enumerate().find(|(_, (_, t))| *t == Tool::Coexist(CoexistTool::Dsh)).unwrap();
        let desktop = home.join(".dsh/profiles/desktop/cordis.patch.yml");
        assert_eq!(outs[i].file.as_deref(), Some(desktop.as_path()));
        let web = std::fs::read_to_string(home.join(".dsh/profiles/web/cordis.patch.yml")).unwrap();
        assert!(web.contains("127.0.0.1:9/v1") && web.contains("AI_SWITCH_API_KEY") && web.contains("ai-switch:"), "{web}");
        assert!(!web.contains("sk-ot-unit-test-0000"), "{web}");
        let cred = std::fs::read_to_string(home.join(".dsh/.credentials.yaml")).unwrap();
        assert!(cred.contains("sk-ot-unit-test-0000"), "{cred}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// 目录下所有文件的内容拼在一起。
    fn read_tree(dir: &Path, out: &mut String) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                read_tree(&p, out);
            } else if let Ok(s) = std::fs::read_to_string(&p) {
                out.push_str(&s);
                out.push('\n');
            }
        }
    }

    fn assert_no_standalone_dirs(home: &Path) {
        for d in [".claude-opentoken", ".codex-opentoken", ".gemini-opentoken"] {
            assert!(!home.join(d).exists(), "不应生成 ~/{d}");
        }
    }

    /// 界面的默认请求：本渠道的默认网关，按默认保存方式。各工具配置里写的都是这个网关，不生成独立目录。
    #[test]
    fn default_gateway_written_everywhere() {
        let home = temp_home("cn2");
        let outs = run_all(Request {
            key: "sk-ot-unit-test-0000".into(),
            gateway: Some(crate::state::apps::GW_DEFAULT.into()),
            opts: Options::default(),
            home: Some(home.clone()),
        });
        for ((name, _), o) in all_tools().iter().zip(&outs) {
            assert!(o.fail.as_ref().is_none_or(Failure::is_connection), "{name}: {:?}", o.fail);
        }
        for f in [".claude/settings.json", ".codex/config.toml", ".gemini/.env"] {
            let body = std::fs::read_to_string(home.join(f)).unwrap();
            let host = crate::state::apps::GW_DEFAULT.trim_start_matches("https://");
            assert!(body.contains(host), "{f}: {body}");
        }
        let mut all = String::new();
        read_tree(&home, &mut all);
        // 不能混进 core 的默认地址（CLI 用的 gw 节点）
        assert!(!all.contains("://gw.opentoken.io"), "{all}");
        assert_no_standalone_dirs(&home);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn overwrite_and_no_switch_follow_cli_flags() {
        let home = temp_home("flags");
        let outs = run_all(Request {
            key: "sk-ot-unit-test-0000".into(),
            gateway: Some("http://127.0.0.1:9".into()),
            opts: Options {
                overwrite: true,
                no_switch: true,
                no_ccswitch: true,
            },
            home: Some(home.clone()),
        });
        assert!(home.join(".claude/settings.json").is_file());
        assert!(!home.join(".claude-opentoken").exists());
        assert!(home.join(".codex/config.toml").is_file());
        assert!(!home.join(".codex-opentoken").exists());
        for o in &outs {
            assert_eq!(o.switch.level, Level::Skip);
            assert_eq!(o.ccswitch.level, Level::Skip);
        }
        assert!(home.join(".gemini/.env").is_file());
        assert!(!home.join(".gemini-opentoken").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// WorkBuddy 一个模型都写不进去：说清楚被谁占用、怎么处理，不再报「请先配置 API Key」。
    #[test]
    fn workbuddy_occupied_failure() {
        let raw = "模型已被 WorkBuddy 里其他配置占用：CC Switch 的供应商 op（86 个模型）。在 CC Switch 中删除供应商 op后重试";
        let f = Failure::occupied(raw).unwrap();
        assert_eq!(f.why, "模型已被 WorkBuddy 里其他配置占用：CC Switch 的供应商 op（86 个模型）");
        assert_eq!(f.fix, "在 CC Switch 中删除供应商 op后重试");
        assert!(f.code.is_empty() && !f.is_connection());
        assert!(Failure::occupied("写入配置失败").is_none());
        // 成功时只有接管说明，没有「已存在，未写入」
        let mut o = Outcome::test_failed(f);
        o.fail = None;
        o.models = Check::new(Level::Ok, "已写入 89 个模型");
        o.notes = vec!["已接管 CC Switch 的供应商 op 的 86 个模型，该供应商已删除".into()];
        assert_eq!(o.notices(), o.notes);
    }

    /// 只配置 WorkBuddy（验收用，HOME 指向复制出来的配置）：
    /// `OT_E2E_KEY=sk-... OT_E2E_HOME=/tmp/x cargo test workbuddy_real_key -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn workbuddy_real_key() {
        let key = std::env::var("OT_E2E_KEY").expect("OT_E2E_KEY");
        let home = PathBuf::from(std::env::var("OT_E2E_HOME").expect("OT_E2E_HOME"));
        let req = Request {
            key,
            gateway: Some(crate::state::apps::GW_DEFAULT.into()),
            opts: Options::default(),
            home: Some(home),
        };
        let o = runtime().block_on(configure(Tool::Coexist(CoexistTool::WorkBuddy), req));
        println!(
            "ok={} models={:?} ccswitch={:?} switch={:?} file={:?} notices={:?} fail={:?}",
            o.ok(), o.models.text, o.ccswitch.text, o.switch.text, o.file, o.notices(), o.fail
        );
    }

    /// 用真实 Key 在指定目录下配置所有工具，用来和 CLI 的结果对比：
    /// `OT_E2E_KEY=sk-... OT_E2E_HOME=/tmp/x cargo test e2e_real_key -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn e2e_real_key() {
        let key = std::env::var("OT_E2E_KEY").expect("OT_E2E_KEY");
        let home = PathBuf::from(std::env::var("OT_E2E_HOME").expect("OT_E2E_HOME"));
        let outs = run_all(Request {
            key,
            gateway: std::env::var("OT_E2E_GATEWAY").ok(),
            opts: Options {
                overwrite: std::env::var_os("OT_E2E_OVERWRITE").is_some(),
                ..Default::default()
            },
            home: Some(home),
        });
        for ((name, _), o) in all_tools().iter().zip(&outs) {
            println!(
                "{name:<15} ok={} models={:?} ccswitch={:?} switch={:?} file={:?} fail={:?}",
                o.ok(), o.models.text, o.ccswitch.text, o.switch.text, o.file, o.fail
            );
        }
    }

    /// 一键配置各步骤耗时：和界面一样 9 个工具并行（「Claude」一项是两个工具），分别记保存（拉模型列表 + 写配置 + CC Switch）和连接测试。
    /// `OT_E2E_KEY=sk-... cargo test timing_real_key -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn timing_real_key() {
        use opentoken_core::fetch_models::{FetchOptions, fetch_models_for_base_url};

        let key = std::env::var("OT_E2E_KEY").expect("OT_E2E_KEY");
        let gw = crate::state::apps::GW_DEFAULT;
        let rt = runtime();
        let ms = |t: Instant| t.elapsed().as_millis();
        for round in 1..=3 {
            let home = temp_home("timing");
            let req = Request {
                key: key.clone(),
                gateway: Some(gw.into()),
                opts: Options::default(),
                home: Some(home.clone()),
            };
            let start = Instant::now();
            let handles: Vec<_> = all_tools()
                .into_iter()
                .map(|(name, tool)| {
                    let (h, req) = (rt.handle().clone(), req.clone());
                    rt.spawn_blocking(move || {
                        h.block_on(async {
                            let ctx = req.context().unwrap();
                            let url = tool.endpoint(gw);
                            let t = Instant::now();
                            // 和 configure 一样，要切换 CC Switch 的四个工具串行保存（等锁的时间算在保存里）
                            let guard = match tool {
                                Tool::Coexist(_) => None,
                                _ => Some(SWITCH_LOCK.lock().await),
                            };
                            let saved = save(tool, &ctx, &req.key, Some(&url), req.opts.sync()).await;
                            drop(guard);
                            let save_ms = ms(t);
                            let t = Instant::now();
                            let ok = saved.is_ok() && probe(tool, &ctx).await.is_ok();
                            (name, save_ms, ms(t), ok, ms(start))
                        })
                    })
                })
                .collect();
            let rows = rt.block_on(join_all(handles));
            println!("round {round}: wall {}ms", ms(start));
            for r in rows {
                let (name, save_ms, test_ms, ok, done) = r.unwrap();
                println!("    {name:<15} save {save_ms:>5}ms  test {test_ms:>5}ms  done@{done:>5}ms ok={ok}");
            }
            let _ = std::fs::remove_dir_all(&home);
        }
        // 单独拉一次模型列表，看保存里网络占多少
        for (label, url, opts) in [
            ("anthropic", gw.to_string(), FetchOptions::anthropic()),
            ("responses", format!("{gw}/v1"), FetchOptions::responses()),
        ] {
            let t = Instant::now();
            let f = rt.block_on(fetch_models_for_base_url(&url, &key, &opts));
            println!("fetch models {label}: {}ms has_models={}", ms(t), f.has_models());
        }
    }
}
