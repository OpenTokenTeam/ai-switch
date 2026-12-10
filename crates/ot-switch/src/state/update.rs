//! 版本更新：从 Gitee 和 GitHub 的发行版读最新版本，比较版本号，下载安装包。
//!
//! 默认同时请求 Gitee（国内快）和 GitHub 的 `releases/latest`：`tag_name` 是版本号，附件里按本机架构挑 dmg。
//! 两边都拿到取版本高的，版本相同优先 Gitee，另一边的下载地址留作备用（见 [`merge`]）；
//! 一边失败用另一边。发版流程见 `docs/development.md`。
//!
//! `OT_SWITCH_UPDATE_URL` 也可以指向一个自己写的清单（测试用），设置时只查这一个地址：
//!
//! ```json
//! {
//!   "version": "0.2.0",
//!   "date": "2026-12-01",
//!   "size": "14.2 MB",
//!   "notes": ["新增……", "修复……"],
//!   "url": "https://…/AI-Switch-0.2.0-arm64.dmg"
//! }
//! ```
//!
//! 网络请求走 reqwest，须在 tokio 上下文里跑（见 `runtime::Tokio::run`）。

use std::cmp::Ordering;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::Duration;

use serde_json::Value;

/// Gitee 发行版（国内发布地址）：gif001/ai-switch 的最新发行版（0.0.8 及以前是 gif001/ot-switch，已不维护）。
pub const GITEE_URL: &str = "https://gitee.com/api/v5/repos/gif001/ai-switch/releases/latest";

/// GitHub Release：公开仓库 OpenTokenTeam/ai-switch 的最新 Release（0.0.8 及以前是 OpenTokenTeam/OT-Switch，已不维护）。
pub const GITHUB_URL: &str = "https://api.github.com/repos/OpenTokenTeam/ai-switch/releases/latest";

/// 单个来源查询的超时：GitHub 不通时不拖慢整体。
const SOURCE_TIMEOUT: Duration = Duration::from_secs(8);

/// 当前版本，取自 `Cargo.toml`。
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// 查询地址。
#[derive(Clone, Debug, PartialEq)]
pub enum Endpoints {
    /// `OT_SWITCH_UPDATE_URL`：只查这一个地址。
    Single(String),
    /// 同时查 Gitee 和 GitHub。
    Both { gitee: String, github: String },
}

/// 实际使用的查询地址。`OT_SWITCH_UPDATE_URL` 可临时指向别处（测试发版用）；
/// 调试构建里 `OT_SWITCH_GITEE_URL` / `OT_SWITCH_GITHUB_URL` 可分别换掉两个来源（本地模拟测试用，正式包不认）。
pub fn endpoints() -> Endpoints {
    let env = |k: &str| std::env::var(k).ok().filter(|u| !u.trim().is_empty());
    if let Some(u) = env("OT_SWITCH_UPDATE_URL") {
        return Endpoints::Single(u);
    }
    let dev = |k: &str| if cfg!(debug_assertions) { env(k) } else { None };
    Endpoints::Both {
        gitee: dev("OT_SWITCH_GITEE_URL").unwrap_or_else(|| GITEE_URL.into()),
        github: dev("OT_SWITCH_GITHUB_URL").unwrap_or_else(|| GITHUB_URL.into()),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub date: String,
    /// 安装包大小，按清单原样显示（清单里写字节数时换成 MB）。
    pub size: String,
    /// 安装包字节数，知道时下载完核对。
    pub bytes: Option<u64>,
    /// 更新说明，一条一行。
    pub notes: Vec<String>,
    /// 安装包下载地址。
    pub url: String,
    /// 备用下载地址（另一个来源的同版本安装包），首选地址下载失败时依次换用。
    pub mirrors: Vec<String>,
}

/// 解析查询结果：GitHub Release（有 `tag_name`）或自己写的清单；缺版本号 / 安装包或版本号认不出时报错。
pub fn parse(raw: &str) -> Result<Manifest, String> {
    let raw = raw.trim_start_matches('\u{feff}').trim_start();
    if raw.starts_with('<') {
        // 私有仓库的 raw 地址会跳到登录页
        return Err("版本清单地址返回的是网页（可能需要登录），不是 JSON".into());
    }
    let v: Value = serde_json::from_str(raw).map_err(|_| "版本清单不是有效的 JSON".to_string())?;
    if v.get("tag_name").is_some() {
        return parse_release(&v, ARCH, crate::state::channel::CURRENT.id, PKG_EXT);
    }
    let s = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };
    let version = s("version").trim_start_matches(['v', 'V']).to_string();
    if Version::parse(&version).is_none() {
        return Err(format!("版本清单里的版本号不对：{:?}", s("version")));
    }
    let url = s("url").to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("版本清单里缺少安装包下载地址".into());
    }
    let bytes = v.get("size").and_then(Value::as_u64);
    let size = match v.get("size") {
        Some(Value::String(t)) => t.trim().to_string(),
        _ => bytes.map(human_size).unwrap_or_default(),
    };
    let notes = v
        .get("notes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    Ok(Manifest {
        version,
        date: s("date").to_string(),
        size,
        bytes,
        notes,
        url,
        mirrors: Vec::new(),
    })
}

/// 本机架构在安装包文件名里的写法（打包脚本用 `uname -m`：arm64 / x86_64）。
#[cfg(target_arch = "aarch64")]
const ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
const ARCH: &str = "x86_64";

/// 本平台的安装包扩展名：macOS 是 dmg，Windows 是直接运行的 exe（`AI-Switch-<版本>-<渠道>.exe`）。
/// 两个平台的安装包放在同一个发行版里，各取各的。
#[cfg(not(windows))]
pub const PKG_EXT: &str = ".dmg";
#[cfg(windows)]
pub const PKG_EXT: &str = ".exe";

/// 安装包属于哪个渠道：文件名里带 `-dktoken` / `-opentoken` / `-xiaozhang` 的是那个渠道；
/// 不带渠道标识的（单架构包 `AI-Switch-<版本>-<架构>.dmg`、0.0.7 及以前的 `OT-Switch-<版本>-<架构>.dmg`）算 opentoken。
fn channel_of(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    crate::state::channel::CHANNELS
        .iter()
        .map(|c| c.id)
        .find(|id| name.contains(&format!("-{id}")))
        .unwrap_or("opentoken")
}

/// GitHub Release / Gitee 发行版 → 清单：`tag_name` 是版本号，附件里只看本渠道、本平台（`ext`：dmg / exe）的安装包，
/// 挑本机架构的，没有就挑 universal 包，再没有就用不标架构的那个（渠道通用包 `AI-Switch-<版本>-<渠道>.dmg`）。
///
/// Gitee 的格式基本一样，差别：附件没有 `size`，没有 `published_at`（用 `created_at`），
/// 附件里还有自动生成的源码 zip / tar.gz（不是 dmg，被过滤掉）。
fn parse_release(v: &Value, arch: &str, channel: &str, ext: &str) -> Result<Manifest, String> {
    let tag = v
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if Version::parse(&version).is_none() {
        return Err(format!("最新发行版的版本号不对：{tag:?}"));
    }
    // GitHub 的 latest 不返回预发布；Gitee 不保证，这里再挡一下
    if v.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return Err(format!("最新发行版 v{version} 是预发布版本"));
    }
    let dmgs: Vec<&Value> = v
        .get("assets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|x| {
                    let name = x.get("name").and_then(Value::as_str).unwrap_or("");
                    name.to_ascii_lowercase().ends_with(ext) && channel_of(name) == channel
                })
                .collect()
        })
        .unwrap_or_default();
    let has = |x: &&&Value, key: &str| {
        x.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.to_ascii_lowercase().contains(key))
    };
    let untagged = |x: &&&Value| !["arm64", "x86_64", "universal"].iter().any(|a| has(x, a));
    let asset = dmgs
        .iter()
        .find(|x| has(x, arch))
        .or_else(|| dmgs.iter().find(|x| has(x, "universal")))
        .or_else(|| dmgs.iter().find(untagged))
        .ok_or_else(|| format!("最新版 v{version} 没有适用于本机（{channel} 渠道，{arch}）的安装包"))?;
    let url = asset
        .get("browser_download_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !(url.starts_with("https://") || dev_loopback(&url)) {
        return Err("最新发行版里缺少安装包下载地址".into());
    }
    let bytes = asset.get("size").and_then(Value::as_u64);
    let size = bytes.map(human_size).unwrap_or_default();
    // 发布时间 2026-11-18T10:10:48Z / 2026-11-18T18:10:48+08:00 → 2026-11-18
    let date = v
        .get("published_at")
        .or_else(|| v.get("created_at"))
        .and_then(Value::as_str)
        .and_then(|d| d.get(..10))
        .unwrap_or("")
        .to_string();
    // Release 说明里的列表项当作更新说明
    let notes = v
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- "))
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect();
    Ok(Manifest {
        version,
        date,
        size,
        bytes,
        notes,
        url,
        mirrors: Vec::new(),
    })
}

/// 调试构建里允许本机 http 下载地址（本地模拟 Gitee / GitHub 用）；正式包只认 https。
fn dev_loopback(url: &str) -> bool {
    cfg!(debug_assertions)
        && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
}

/// 字节数 → `14.2 MB`。
pub fn human_size(bytes: u64) -> String {
    const MB: f64 = 1024. * 1024.;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// 版本号：`1.2.3`、`v1.2`、`1.3.0-beta.2`。数字段不足三段补 0；带预发布后缀的比正式版小。
#[derive(Debug, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        // 去掉构建信息（+ 后面），不参与比较
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, p.split('.').map(String::from).collect()),
            None => (s, Vec::new()),
        };
        let parts: Vec<u64> = core
            .split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        let mut c = [0; 3];
        c[..parts.len()].copy_from_slice(&parts);
        Some(Self { core: c, pre })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core.cmp(&other.core).then_with(|| {
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                // 预发布段逐个比：都是数字按数字，否则按字符串；数字段比字母段小
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if o != Ordering::Equal {
                            return o;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// `remote` 比 `current` 新才算有更新；任一边认不出都当没有。
pub fn is_newer(remote: &str, current: &str) -> bool {
    match (Version::parse(remote), Version::parse(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn client(timeout: Option<Duration>) -> Result<reqwest::Client, String> {
    let b = reqwest::Client::builder()
        .user_agent(concat!("ot-switch/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8));
    let b = match timeout {
        Some(t) => b.timeout(t),
        // 下载不限总时长，但 30 秒没收到数据就算失败，好换备用地址
        None => b.read_timeout(Duration::from_secs(30)),
    };
    b.build().map_err(|e| format!("无法发起网络请求：{e}"))
}

fn net_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "网络超时".into()
    } else if e.is_connect() {
        "无法连接更新服务器".into()
    } else if let Some(s) = e.status() {
        match s.as_u16() {
            403 | 429 => format!("访问受限或请求太频繁（HTTP {}）", s.as_u16()),
            c => format!("更新服务器返回 HTTP {c}"),
        }
    } else {
        format!("网络错误：{e}")
    }
}

/// 拉取并解析一个版本清单，`timeout` 是整个请求的时限。
pub async fn fetch(url: String, timeout: Duration) -> Result<Manifest, String> {
    let resp = client(Some(timeout))?
        .get(&url)
        // GitHub 接口要求带 User-Agent（`client` 里已设）；这个 Accept 对 Gitee 和自己写的清单也没影响
        .header("Accept", "application/vnd.github+json, application/json")
        .send()
        .await
        .map_err(net_error)?;
    // 仓库还没有发行版时 GitHub / Gitee 都返回 404
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("还没有发布版本（HTTP 404）".into());
    }
    let resp = resp.error_for_status().map_err(net_error)?;
    let body = resp.text().await.map_err(net_error)?;
    parse(&body)
}

/// 查最新版本：`Single` 只查一个地址；`Both` 并发查 Gitee 和 GitHub，结果按 [`merge`] 合并。
pub async fn fetch_latest(ep: Endpoints) -> Result<Manifest, String> {
    match ep {
        Endpoints::Single(url) => fetch(url, Duration::from_secs(15)).await,
        Endpoints::Both { gitee, github } => {
            let (g, h) =
                futures::join!(fetch(gitee, SOURCE_TIMEOUT), fetch(github, SOURCE_TIMEOUT));
            if let Err(e) = &g {
                eprintln!("[update] Gitee：{e}");
            }
            if let Err(e) = &h {
                eprintln!("[update] GitHub：{e}");
            }
            merge(g, h)
        }
    }
}

/// 合并两个来源的结果：
/// - 都拿到：取版本高的；版本相同用 Gitee（下载快），GitHub 的地址留作备用，Gitee 缺的大小、日期、说明用 GitHub 的补上；
/// - 一边失败：用另一边；
/// - 都失败：报错里写明两边各自的原因。
pub fn merge(
    gitee: Result<Manifest, String>,
    github: Result<Manifest, String>,
) -> Result<Manifest, String> {
    match (gitee, github) {
        (Ok(mut g), Ok(h)) => match Version::parse(&g.version).cmp(&Version::parse(&h.version)) {
            Ordering::Less => Ok(h),
            Ordering::Greater => Ok(g),
            Ordering::Equal => {
                if g.bytes.is_none() && g.size.is_empty() {
                    g.size = h.size;
                    g.bytes = h.bytes;
                }
                if g.date.is_empty() {
                    g.date = h.date;
                }
                if g.notes.is_empty() {
                    g.notes = h.notes;
                }
                g.mirrors.push(h.url);
                g.mirrors.extend(h.mirrors);
                Ok(g)
            }
        },
        (Ok(m), Err(_)) | (Err(_), Ok(m)) => Ok(m),
        (Err(a), Err(b)) => Err(format!("Gitee：{a}；GitHub：{b}")),
    }
}

/// 下载进度，后台写、界面读。
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    pub fn set(&self, done: u64, total: u64) {
        self.total.store(total, AtomicOrdering::Relaxed);
        self.done.store(done, AtomicOrdering::Relaxed);
    }

    /// 0–100；还不知道总大小时为 0。
    pub fn percent(&self) -> u32 {
        let (d, t) = (
            self.done.load(AtomicOrdering::Relaxed),
            self.total.load(AtomicOrdering::Relaxed),
        );
        (d.min(t) * 100).checked_div(t).unwrap_or(0) as u32
    }

    /// 总字节数，下载开始后才知道（取自 `Content-Length`）；不知道时为 0。
    pub fn total(&self) -> u64 {
        self.total.load(AtomicOrdering::Relaxed)
    }
}

/// 下载地址里的文件名；取不到时按版本号起一个。
pub fn file_name(m: &Manifest) -> String {
    let tail = m
        .url
        .split(['?', '#'])
        .next()
        .and_then(|u| u.rsplit('/').next())
        .unwrap_or("")
        .trim();
    let ok = !tail.is_empty()
        && tail != "."
        && tail != ".."
        && !tail.contains(['\\', ':', '%'])
        && tail.len() <= 200;
    if ok {
        tail.to_string()
    } else {
        format!("AI-Switch-{}{PKG_EXT}", m.version)
    }
}

/// 安装包放「下载」目录，没有就放临时目录。
pub fn download_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(std::env::temp_dir)
}

/// 下载地址的主机名，日志和报错里区分来源用。
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// 下载安装包到 `dir`：先用首选地址，失败（连不上、HTTP 错误、大小或格式不对）就依次换备用地址重下。
/// 进度条每换一次地址从 0 重新走。返回最终路径。
pub async fn download(
    m: Manifest,
    dir: PathBuf,
    progress: Arc<Progress>,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建目录 {}：{e}", dir.display()))?;
    let dest = dir.join(file_name(&m));
    let mut errs = Vec::new();
    for url in std::iter::once(&m.url).chain(&m.mirrors) {
        match download_one(url, m.bytes, &dest, &progress).await {
            Ok(()) => return Ok(dest),
            Err(e) => {
                eprintln!("[update] 从 {} 下载失败：{e}", host(url));
                errs.push((host(url), e));
            }
        }
    }
    Err(match errs.as_slice() {
        [(_, e)] => e.clone(),
        _ => errs
            .iter()
            .map(|(h, e)| format!("{h}：{e}"))
            .collect::<Vec<_>>()
            .join("；"),
    })
}

/// 从一个地址下载到 `dest`：先写 `.part`，核对完整后改名。
async fn download_one(
    url: &str,
    expect: Option<u64>,
    dest: &Path,
    progress: &Progress,
) -> Result<(), String> {
    progress.set(0, 0);
    let mut resp = client(None)?
        .get(url)
        .send()
        .await
        .map_err(net_error)?
        .error_for_status()
        .map_err(net_error)?;
    let total = resp.content_length().or(expect).unwrap_or(0);
    if let (Some(want), Some(got)) = (expect, resp.content_length())
        && want != got
    {
        return Err(format!(
            "安装包大小不对（应为 {want} 字节，服务器给的是 {got} 字节）"
        ));
    }
    progress.set(0, total);
    let part = part_path(dest);
    let mut f =
        std::fs::File::create(&part).map_err(|e| format!("无法写入 {}：{e}", part.display()))?;
    let mut done = 0u64;
    let res: Result<(), String> = async {
        while let Some(chunk) = resp.chunk().await.map_err(net_error)? {
            f.write_all(&chunk)
                .map_err(|e| format!("写入安装包失败：{e}"))?;
            done += chunk.len() as u64;
            progress.set(done, total.max(done));
        }
        f.flush().map_err(|e| format!("写入安装包失败：{e}"))?;
        if total > 0 && done < total {
            return Err("下载不完整，请重试".into());
        }
        if expect.is_some_and(|want| want != done) {
            return Err("安装包大小不对".into());
        }
        check_package(&part)
    }
    .await;
    drop(f);
    if let Err(e) = res {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dest).map_err(|e| format!("无法保存安装包：{e}"))?;
    progress.set(done, done);
    Ok(())
}

/// 下载到的文件是不是本平台的安装包（拿到网页、半截文件时这里就能发现）。
fn check_package(path: &Path) -> Result<(), String> {
    if PKG_EXT == ".exe" { check_exe(path) } else { check_dmg(path) }
}

/// Windows 可执行文件：开头 `MZ`，0x3C 处指向的位置是 `PE\0\0`，机器类型是 x86-64（0x8664）。
fn check_exe(path: &Path) -> Result<(), String> {
    let bad = || "下载到的不是有效的安装包".to_string();
    let b = std::fs::read(path).map_err(|e| format!("读取安装包失败：{e}"))?;
    let pe = b.get(0x3C..0x40).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize).ok_or_else(bad)?;
    let ok = b.starts_with(b"MZ")
        && b.get(pe..pe + 4) == Some(&b"PE\0\0"[..])
        && b.get(pe + 4..pe + 6) == Some(&0x8664u16.to_le_bytes()[..]);
    if ok { Ok(()) } else { Err(bad()) }
}

/// dmg（UDIF）最后 512 字节是以 `koly` 开头的尾块。
fn check_dmg(path: &Path) -> Result<(), String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let bad = || "下载到的不是有效的安装包".to_string();
    let mut f = std::fs::File::open(path).map_err(|e| format!("读取安装包失败：{e}"))?;
    f.seek(SeekFrom::End(-512)).map_err(|_| bad())?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(|_| bad())?;
    if &magic == b"koly" {
        Ok(())
    } else {
        Err(bad())
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// 截图和交互测试用的假清单。
#[cfg(feature = "screenshot")]
pub fn demo_manifest() -> Manifest {
    Manifest {
        version: "0.2.0".into(),
        date: "2026-11-20".into(),
        size: "14.2 MB".into(),
        bytes: None,
        notes: vec![
            "右上角版本号可检查更新、下载新版本".into(),
            "配置结果可展开查看每个工具的详情".into(),
            "可点击的地方统一显示手型光标".into(),
        ],
        url: "https://example.com/AI-Switch-0.2.0-arm64.dmg".into(),
        mirrors: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_full_manifest() {
        let m = parse(
            r#"{"version":"v0.2.0","date":"2026-12-01","size":"14.2 MB",
                "notes":["新增 A"," ","修复 B"],"url":"https://x.io/a/AI-Switch-0.2.0-arm64.dmg?t=1"}"#,
        )
        .unwrap();
        assert_eq!(m.version, "0.2.0");
        assert_eq!(m.date, "2026-12-01");
        assert_eq!(m.size, "14.2 MB");
        assert_eq!(m.notes, vec!["新增 A", "修复 B"]);
        assert_eq!(file_name(&m), "AI-Switch-0.2.0-arm64.dmg");
    }

    #[test]
    fn parse_optional_fields_and_byte_size() {
        let m = parse(r#"{"version":"1.0","size":14889000,"url":"http://x.io/"}"#).unwrap();
        assert_eq!(m.size, "14.2 MB");
        assert!(m.notes.is_empty() && m.date.is_empty());
        // 地址里没有文件名：按版本号起
        assert_eq!(file_name(&m), "AI-Switch-1.0.dmg");
        assert_eq!(human_size(2048), "2 KB");
    }

    #[test]
    fn exe_check() {
        let dir = std::env::temp_dir().join(format!("ot-switch-exe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut good = vec![0u8; 512];
        good[..2].copy_from_slice(b"MZ");
        good[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        good[0x80..0x84].copy_from_slice(b"PE\0\0");
        good[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        let f = dir.join("a.exe");
        std::fs::write(&f, &good).unwrap();
        assert!(check_exe(&f).is_ok());
        std::fs::write(&f, b"<html>not found</html>").unwrap();
        assert!(check_exe(&f).is_err());
        good[0x84] = 0x4c; // i386
        std::fs::write(&f, &good).unwrap();
        assert!(check_exe(&f).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_rejects_bad_manifest() {
        assert!(parse("<html>login</html>").is_err());
        assert!(parse(r#"{"url":"https://x.io/a.dmg"}"#).is_err());
        assert!(parse(r#"{"version":"latest","url":"https://x.io/a.dmg"}"#).is_err());
        assert!(parse(r#"{"version":"1.2.0"}"#).is_err());
        assert!(parse(r#"{"version":"1.2.0","url":"file:///etc/passwd"}"#).is_err());
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(is_newer("1.2.1", "1.2"));
        assert!(!is_newer("1.2", "1.2.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        // 预发布比正式版小
        assert!(is_newer("1.3.0", "1.3.0-beta.2"));
        assert!(!is_newer("1.3.0-beta.2", "1.3.0"));
        assert!(is_newer("1.3.0-beta.10", "1.3.0-beta.2"));
        assert!(is_newer("1.3.0-rc.1", "1.3.0-beta.9"));
        assert!(is_newer("1.3.0-beta.1", "1.3.0-beta"));
        // 构建信息不参与比较
        assert!(!is_newer("1.3.0+42", "1.3.0"));
        // 认不出的当没有更新
        assert!(!is_newer("abc", "0.1.0"));
        assert!(!is_newer("1.2.3.4", "0.1.0"));
    }

    #[test]
    fn progress_percent() {
        let p = Progress::default();
        assert_eq!(p.percent(), 0);
        p.set(37, 100);
        assert_eq!(p.percent(), 37);
        p.set(150, 100);
        assert_eq!(p.percent(), 100);
    }

    /// GitHub `releases/latest` 返回的格式（字段按实际接口精简）。
    const RELEASE: &str = r###"{
        "tag_name": "v0.0.2",
        "name": "OT Switch v0.0.2",
        "draft": false,
        "prerelease": false,
        "published_at": "2026-11-20T10:10:48Z",
        "body": "## 更新\r\n- 新增 A\r\n- 修复 B\r\n\r\n## 安装\r\n1. 打开 dmg",
        "assets": [
            {"name": "AI-Switch-0.0.2-x86_64.dmg", "size": 14000000,
             "browser_download_url": "https://github.com/OpenTokenTeam/OT-Switch/releases/download/v0.0.2/AI-Switch-0.0.2-x86_64.dmg"},
            {"name": "AI-Switch-0.0.2-arm64.dmg", "size": 13327968,
             "browser_download_url": "https://github.com/OpenTokenTeam/OT-Switch/releases/download/v0.0.2/AI-Switch-0.0.2-arm64.dmg"}
        ]
    }"###;

    #[test]
    fn parse_github_release() {
        let m = parse(RELEASE).unwrap();
        assert_eq!(m.version, "0.0.2");
        assert_eq!(m.date, "2026-11-20");
        assert_eq!(m.notes, vec!["新增 A", "修复 B"]);
        let v: Value = serde_json::from_str(RELEASE).unwrap();
        let arm = parse_release(&v, "arm64", "opentoken", ".dmg").unwrap();
        assert_eq!(file_name(&arm), "AI-Switch-0.0.2-arm64.dmg");
        assert_eq!(arm.size, "12.7 MB");
        let intel = parse_release(&v, "x86_64", "opentoken", ".dmg").unwrap();
        assert_eq!(file_name(&intel), "AI-Switch-0.0.2-x86_64.dmg");
    }

    #[test]
    fn github_release_picks_universal_or_fails() {
        let one = |name: &str| {
            serde_json::json!({
                "tag_name": "v1.0.0",
                "assets": [
                    {"name": "Source.zip", "size": 1, "browser_download_url": "https://x.io/Source.zip"},
                    {"name": name, "size": 1, "browser_download_url": format!("https://x.io/{name}")}
                ]
            })
        };
        let m = parse_release(&one("AI-Switch-1.0.0-universal.dmg"), "arm64", "opentoken", ".dmg").unwrap();
        assert_eq!(file_name(&m), "AI-Switch-1.0.0-universal.dmg");
        // 只有别的架构的包：报错，不下错的包
        assert!(parse_release(&one("AI-Switch-1.0.0-x86_64.dmg"), "arm64", "opentoken", ".dmg").is_err());
        // 没有 dmg
        assert!(
            parse_release(
                &serde_json::json!({"tag_name": "v1.0.0", "assets": []}),
                "arm64",
                "opentoken",
                ".dmg"
            )
            .is_err()
        );
        // 版本号认不出
        assert!(parse_release(&serde_json::json!({"tag_name": "nightly"}), "arm64", "opentoken", ".dmg").is_err());
    }

    /// 一个发行版里放三个渠道包：每个渠道只挑自己的。
    #[test]
    fn release_picks_own_channel() {
        let assets: Vec<Value> = ["AI-Switch-0.0.9-dktoken.dmg", "AI-Switch-0.0.9-opentoken.dmg", "AI-Switch-0.0.9-xiaozhang.dmg"]
            .iter()
            .map(|n| serde_json::json!({"name": n, "size": 1, "browser_download_url": format!("https://x.io/{n}")}))
            .collect();
        let v = serde_json::json!({"tag_name": "v0.0.9", "assets": assets});
        let pick = |ch: &str| file_name(&parse_release(&v, "arm64", ch, ".dmg").unwrap());
        assert_eq!(pick("opentoken"), "AI-Switch-0.0.9-opentoken.dmg");
        assert_eq!(pick("dktoken"), "AI-Switch-0.0.9-dktoken.dmg");
        assert_eq!(pick("xiaozhang"), "AI-Switch-0.0.9-xiaozhang.dmg");
        // 别的渠道没有包：报错，不下错渠道的包
        let only_dk = serde_json::json!({"tag_name": "v1.0.0", "assets": [
            {"name": "AI-Switch-1.0.0-dktoken.dmg", "size": 1, "browser_download_url": "https://x.io/a.dmg"}]});
        assert!(parse_release(&only_dk, "arm64", "xiaozhang", ".dmg").is_err());
        assert!(parse_release(&only_dk, "arm64", "opentoken", ".dmg").is_err());
        assert_eq!(channel_of("AI-Switch-0.0.8-arm64.dmg"), "opentoken");
        // Windows 版挑同一个发行版里本渠道的 exe，不会挑到 dmg
        let mixed = serde_json::json!({"tag_name": "v0.0.11", "assets": [
            {"name": "AI-Switch-0.0.11-dktoken.dmg", "size": 1, "browser_download_url": "https://x.io/a.dmg"},
            {"name": "AI-Switch-0.0.11-dktoken.exe", "size": 2, "browser_download_url": "https://x.io/AI-Switch-0.0.11-dktoken.exe"},
            {"name": "AI-Switch-0.0.11-opentoken.exe", "size": 3, "browser_download_url": "https://x.io/AI-Switch-0.0.11-opentoken.exe"}]});
        let m = parse_release(&mixed, "x86_64", "dktoken", ".exe").unwrap();
        assert_eq!((file_name(&m).as_str(), m.bytes), ("AI-Switch-0.0.11-dktoken.exe", Some(2)));
        assert!(parse_release(&mixed, "x86_64", "xiaozhang", ".exe").is_err());
        assert_eq!(file_name(&parse_release(&mixed, "arm64", "dktoken", ".dmg").unwrap()), "a.dmg");
        assert_eq!(channel_of("AI-Switch-0.0.9-opentoken.dmg"), "opentoken");
        assert_eq!(channel_of("AI-Switch-0.0.9-XiaoZhang.dmg"), "xiaozhang");
    }

    /// Gitee `releases/latest` 的格式（按 2026-11 实际接口整理）：附件没有 `size`，
    /// 时间是带时区的 `created_at`，附件里带 Gitee 自动生成的源码包。
    const GITEE_RELEASE: &str = r###"{
        "id": 512345,
        "tag_name": "v0.0.6",
        "target_commitish": "master",
        "prerelease": false,
        "name": "OT Switch v0.0.6",
        "body": "- 新增 Gitee 发布地址\n- 修复 B",
        "author": {"login": "gif001"},
        "created_at": "2026-11-25T09:30:00+08:00",
        "assets": [
            {"browser_download_url": "https://gitee.com/gif001/ot-switch/releases/download/v0.0.6/AI-Switch-0.0.6-arm64.dmg",
             "name": "AI-Switch-0.0.6-arm64.dmg"},
            {"browser_download_url": "https://gitee.com/gif001/ot-switch/archive/refs/tags/v0.0.6.zip",
             "name": "v0.0.6.zip"},
            {"browser_download_url": "https://gitee.com/gif001/ot-switch/archive/refs/tags/v0.0.6.tar.gz",
             "name": "v0.0.6.tar.gz"}
        ]
    }"###;

    #[test]
    fn parse_gitee_release() {
        let v: Value = serde_json::from_str(GITEE_RELEASE).unwrap();
        let m = parse_release(&v, "arm64", "opentoken", ".dmg").unwrap();
        assert_eq!(m.version, "0.0.6");
        assert_eq!(m.date, "2026-11-25");
        assert_eq!(m.notes, vec!["新增 Gitee 发布地址", "修复 B"]);
        assert_eq!(file_name(&m), "AI-Switch-0.0.6-arm64.dmg");
        assert!(m.url.starts_with("https://gitee.com/"));
        // 没有 size：不显示大小
        assert_eq!((m.size.as_str(), m.bytes), ("", None));
        // 源码包不会被当成安装包
        assert!(parse_release(&v, "x86_64", "opentoken", ".dmg").is_err());
        // 预发布不推送
        let mut pre = v.clone();
        pre["prerelease"] = true.into();
        assert!(parse_release(&pre, "arm64", "opentoken", ".dmg").is_err());
    }

    fn man(version: &str, url: &str, bytes: Option<u64>) -> Manifest {
        Manifest {
            version: version.into(),
            date: String::new(),
            size: bytes.map(human_size).unwrap_or_default(),
            bytes,
            notes: Vec::new(),
            url: url.into(),
            mirrors: Vec::new(),
        }
    }

    #[test]
    fn merge_sources() {
        let gitee = || man("0.0.6", "https://gitee.com/a.dmg", None);
        let github = |v: &str| man(v, "https://github.com/a.dmg", Some(13327968));
        // 都成功、版本相同：用 Gitee，GitHub 留作备用，大小用 GitHub 的
        let m = merge(Ok(gitee()), Ok(github("0.0.6"))).unwrap();
        assert_eq!(m.url, "https://gitee.com/a.dmg");
        assert_eq!(m.mirrors, vec!["https://github.com/a.dmg"]);
        assert_eq!((m.size.as_str(), m.bytes), ("12.7 MB", Some(13327968)));
        // 都成功：取版本高的，版本不同不互为备用
        let m = merge(Ok(gitee()), Ok(github("0.0.7"))).unwrap();
        assert_eq!(
            (m.version.as_str(), m.url.as_str()),
            ("0.0.7", "https://github.com/a.dmg")
        );
        assert!(m.mirrors.is_empty());
        let m = merge(Ok(gitee()), Ok(github("0.0.4"))).unwrap();
        assert_eq!(
            (m.version.as_str(), m.url.as_str()),
            ("0.0.6", "https://gitee.com/a.dmg")
        );
        assert!(m.mirrors.is_empty() && m.size.is_empty());
        // 一边失败用另一边
        let m = merge(
            Err("还没有发布版本（HTTP 404）".into()),
            Ok(github("0.0.4")),
        )
        .unwrap();
        assert_eq!(m.version, "0.0.4");
        let m = merge(Ok(gitee()), Err("网络超时".into())).unwrap();
        assert_eq!(m.url, "https://gitee.com/a.dmg");
        // 都失败：写明两边原因
        let e = merge(
            Err("还没有发布版本（HTTP 404）".into()),
            Err("网络超时".into()),
        )
        .unwrap_err();
        assert_eq!(e, "Gitee：还没有发布版本（HTTP 404）；GitHub：网络超时");
    }

    #[test]
    fn host_of_url() {
        assert_eq!(host("https://gitee.com/a/b.dmg?x=1"), "gitee.com");
        assert_eq!(host("http://127.0.0.1:8080/x"), "127.0.0.1:8080");
    }

    #[test]
    fn endpoints_default_to_both_sources() {
        // 不改环境变量（并行测试会互相影响），只看没设时的默认值
        if std::env::var_os("OT_SWITCH_UPDATE_URL").is_none()
            && std::env::var_os("OT_SWITCH_GITEE_URL").is_none()
            && std::env::var_os("OT_SWITCH_GITHUB_URL").is_none()
        {
            assert_eq!(
                endpoints(),
                Endpoints::Both {
                    gitee: GITEE_URL.into(),
                    github: GITHUB_URL.into()
                }
            );
        }
    }
}

/// 本地模拟：起两个本地 HTTP 服务分别冒充 Gitee 和 GitHub，走真实的网络代码查版本、下载、回退。
/// 看过程：`cargo test mock -- --nocapture`。
#[cfg(test)]
mod mock {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;

    /// 一个模拟站点：`/latest` 是发行版接口，`/dl/<文件名>` 是安装包。
    struct Site {
        name: &'static str,
        /// 发行版里的版本号；`None` 表示还没有发行版（接口 404）。
        ver: Option<&'static str>,
        /// 附件带不带 `size`（Gitee 不带）。
        with_size: bool,
        /// 安装包下载返回的状态码。
        dl_code: u16,
        /// 下载返回 200 但内容不是 dmg（比如网页）。
        broken: bool,
    }

    const DMG_LEN: usize = 64 * 1024;

    /// 假 dmg：内容随意，最后 512 字节以 `koly` 开头。
    fn dmg(tag: u8) -> Vec<u8> {
        let mut b = vec![tag; DMG_LEN];
        b[DMG_LEN - 512..DMG_LEN - 508].copy_from_slice(b"koly");
        b
    }

    /// 起服务，返回发行版接口地址。按路径返回固定内容，没配的路径 404；每个请求打一行日志。
    fn start(site: Site) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let mut routes: HashMap<String, (u16, Vec<u8>)> = HashMap::new();
        if let Some(ver) = site.ver {
            let file = format!("AI-Switch-{ver}-{ARCH}.dmg");
            let mut asset = serde_json::json!({
                "name": file,
                "browser_download_url": format!("{base}/dl/{file}"),
            });
            if site.with_size {
                asset["size"] = DMG_LEN.into();
            }
            let rel = serde_json::json!({
                "tag_name": format!("v{ver}"),
                "prerelease": false,
                "created_at": "2026-11-25T09:30:00+08:00",
                "assets": [asset, {"name": format!("v{ver}.zip"), "browser_download_url": format!("{base}/v{ver}.zip")}],
            });
            routes.insert("/latest".into(), (200, rel.to_string().into_bytes()));
            // 首字节标记来源：Gitee 'E'，GitHub 'H'
            let tag = if site.name == GITEE { b'E' } else { b'H' };
            let body = match (site.dl_code, site.broken) {
                (200, false) => dmg(tag),
                (200, true) => vec![b'<'; DMG_LEN],
                _ => b"error".to_vec(),
            };
            routes.insert(format!("/dl/{file}"), (site.dl_code, body));
        }
        let name = site.name;
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                let _ = r.read_line(&mut line);
                // 读完请求头
                let mut h = String::new();
                while r.read_line(&mut h).is_ok_and(|n| n > 2) {
                    h.clear();
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (code, body) = routes
                    .get(&path)
                    .cloned()
                    .unwrap_or((404, br#"{"message":"404 Not Found"}"#.to_vec()));
                eprintln!("[mock {name}] GET {path} → {code}");
                let _ = write!(
                    s,
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(&body);
            }
        });
        format!("{base}/latest")
    }

    /// 查询结果，和查到时下载到的安装包内容。
    type Outcome = (Result<Manifest, String>, Option<Result<Vec<u8>, String>>);

    fn run(gitee: Site, github: Site) -> Outcome {
        let ep = Endpoints::Both {
            gitee: start(gitee),
            github: start(github),
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let m = rt.block_on(fetch_latest(ep));
        eprintln!("[mock] 查询结果：{m:?}");
        let Ok(m) = &m else { return (m, None) };
        let dir = std::env::temp_dir().join(format!(
            "ot-switch-mock-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let progress = Arc::new(Progress::default());
        let got = rt
            .block_on(download(m.clone(), dir.clone(), progress.clone()))
            .map(|p| std::fs::read(p).unwrap());
        eprintln!(
            "[mock] 下载结果：{} 进度 {}%",
            match &got {
                Ok(b) => format!(
                    "{} 字节，来自 {}",
                    b.len(),
                    if b[0] == b'E' { "Gitee" } else { "GitHub" }
                ),
                Err(e) => e.clone(),
            },
            progress.percent()
        );
        let _ = std::fs::remove_dir_all(&dir);
        (Ok(m.clone()), Some(got))
    }

    const GITEE: &str = "Gitee";
    const GITHUB: &str = "GitHub";

    #[test]
    fn mock_only_gitee_newer() {
        let (m, dl) = run(
            Site {
                name: GITEE,
                ver: Some("0.0.7"),
                with_size: false,
                dl_code: 200,
                broken: false,
            },
            Site {
                name: GITHUB,
                ver: Some("0.0.6"),
                with_size: true,
                dl_code: 200,
                broken: false,
            },
        );
        let m = m.unwrap();
        assert_eq!(m.version, "0.0.7");
        assert!(m.mirrors.is_empty() && m.size.is_empty());
        assert_eq!(dl.unwrap().unwrap()[0], b'E');
    }

    #[test]
    fn mock_only_github_newer() {
        let (m, dl) = run(
            Site {
                name: GITEE,
                ver: None,
                with_size: false,
                dl_code: 200,
                broken: false,
            },
            Site {
                name: GITHUB,
                ver: Some("0.0.7"),
                with_size: true,
                dl_code: 200,
                broken: false,
            },
        );
        let m = m.unwrap();
        assert_eq!((m.version.as_str(), m.size.as_str()), ("0.0.7", "64 KB"));
        assert!(m.mirrors.is_empty());
        assert_eq!(dl.unwrap().unwrap()[0], b'H');
    }

    #[test]
    fn mock_same_version_gitee_download_fails_falls_back() {
        let (m, dl) = run(
            Site {
                name: GITEE,
                ver: Some("0.0.7"),
                with_size: false,
                dl_code: 502,
                broken: false,
            },
            Site {
                name: GITHUB,
                ver: Some("0.0.7"),
                with_size: true,
                dl_code: 200,
                broken: false,
            },
        );
        let m = m.unwrap();
        assert_eq!(m.mirrors.len(), 1);
        // Gitee 附件没有大小，用 GitHub 的
        assert_eq!((m.size.as_str(), m.bytes), ("64 KB", Some(DMG_LEN as u64)));
        let b = dl.unwrap().unwrap();
        assert_eq!((b.len(), b[0]), (DMG_LEN, b'H'));
    }

    #[test]
    fn mock_gitee_serves_non_dmg_falls_back() {
        let (_, dl) = run(
            Site {
                name: GITEE,
                ver: Some("0.0.7"),
                with_size: false,
                dl_code: 200,
                broken: true,
            },
            Site {
                name: GITHUB,
                ver: Some("0.0.7"),
                with_size: true,
                dl_code: 200,
                broken: false,
            },
        );
        assert_eq!(dl.unwrap().unwrap()[0], b'H');
    }

    #[test]
    fn mock_both_fail() {
        let (m, _) = run(
            Site {
                name: GITEE,
                ver: None,
                with_size: false,
                dl_code: 200,
                broken: false,
            },
            Site {
                name: GITHUB,
                ver: None,
                with_size: true,
                dl_code: 200,
                broken: false,
            },
        );
        let e = m.unwrap_err();
        assert!(
            e.starts_with("Gitee：还没有发布版本") && e.contains("；GitHub："),
            "{e}"
        );
    }

    #[test]
    fn mock_download_all_sources_fail() {
        let (_, dl) = run(
            Site {
                name: GITEE,
                ver: Some("0.0.7"),
                with_size: false,
                dl_code: 404,
                broken: false,
            },
            Site {
                name: GITHUB,
                ver: Some("0.0.7"),
                with_size: true,
                dl_code: 500,
                broken: false,
            },
        );
        let e = dl.unwrap().unwrap_err();
        assert!(e.contains("HTTP 404") && e.contains("HTTP 500"), "{e}");
    }
}

/// 真实网络：`cargo test update_real -- --ignored --nocapture`，按实际地址（默认 Gitee + GitHub，
/// 或 `OT_SWITCH_UPDATE_URL`）查最新版本并把安装包下到临时目录。
/// 只看两个来源各自的返回：`cargo test sources_real -- --ignored --nocapture`。
#[cfg(test)]
mod real {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    #[ignore]
    fn sources_real() {
        let rt = rt();
        let g = rt.block_on(fetch(GITEE_URL.into(), SOURCE_TIMEOUT));
        let h = rt.block_on(fetch(GITHUB_URL.into(), SOURCE_TIMEOUT));
        eprintln!("Gitee:  {g:?}\nGitHub: {h:?}");
        let m = merge(g, h);
        eprintln!("合并:   {m:?}");
        m.expect("两个来源都失败");
    }

    #[test]
    #[ignore]
    fn update_real() {
        let rt = rt();
        let m = rt
            .block_on(fetch_latest(endpoints()))
            .expect("fetch manifest");
        eprintln!("{m:?} newer={}", is_newer(&m.version, CURRENT));
        let progress = Arc::new(Progress::default());
        let dir = std::env::temp_dir().join("ot-switch-update-test");
        let path = rt
            .block_on(download(m, dir, progress.clone()))
            .expect("download");
        eprintln!("{} {}%", path.display(), progress.percent());
        assert_eq!(progress.percent(), 100);
    }
}
