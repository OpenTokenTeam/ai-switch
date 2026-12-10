//! 「重启安装」（macOS）：用下载好的 dmg 原地替换正在运行的应用（AI Switch，0.0.7 及以前叫 OT Switch），然后重新打开。
//!
//! 流程：
//! 1. 挂载 dmg（不弹 Finder 窗口），把里面的 `AI Switch.app` 拷到当前应用旁边的隐藏目录，卸载 dmg；
//! 2. 检查拷出来的应用：Bundle ID 必须是本应用，签名要完整；
//! 3. 起一个独立的 `sh` 进程：等本应用退出后把旧应用换成新应用（失败就还原），删掉 dmg，打开新应用；
//! 4. 界面退出。
//!
//! 第 1、2 步失败，或者应用不是从一个可写目录里的 `.app` 运行的（`cargo run`、直接从 dmg 里打开、
//! 被系统随机路径隔离运行、目录没有写权限），就退回老办法：打开 dmg 让用户拖进「应用程序」。
//!
//! dmg 是应用自己下载的，没有「来自互联网」的隔离标记，替换后打开不会再被系统拦。

#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;

/// 安装方式。
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// 已准备好新版本，退出后自动替换并重新打开。
    Relaunch,
    /// 没法自动替换：macOS 已打开 dmg 让用户拖进「应用程序」；Windows 已在资源管理器里选中新 exe。
    OpenedDmg,
}

#[cfg(not(windows))]
pub use mac::install;

/// macOS：挂载 dmg、拷出 .app、校验后替换。
#[cfg(not(windows))]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::Installed;

    /// 本应用的 Bundle ID，和 `packaging/macos/Info.plist` 一致。改名为 AI Switch 后保持不变。
    const BUNDLE_ID: &str = "io.opentoken.ot-switch";
    /// 应用目录名，和打包脚本的 `APP_NAME` 一致。
    const APP_FILE: &str = "AI Switch.app";
    /// 0.0.7 及以前的应用目录名。
    const LEGACY_APP_FILE: &str = "OT Switch.app";

    /// 准备安装：成功时已经起好替换进程，调用方随后退出应用即可。Windows 的做法见文件末尾。
    pub fn install(dmg: &Path) -> Result<Installed, String> {
        match current_bundle().and_then(|app| stage_and_swap(dmg, &app)) {
            Ok(()) => Ok(Installed::Relaunch),
            Err(e) => {
                eprintln!("[update] 无法自动替换，改为打开安装包：{e}");
                Command::new("open")
                    .arg("--")
                    .arg(dmg)
                    .spawn()
                    .map_err(|e| format!("打开安装包失败：{e}"))?;
                Ok(Installed::OpenedDmg)
            }
        }
    }

    /// 正在运行的 `.app` 路径：`…/OT Switch.app/Contents/MacOS/ot-switch` → `…/OT Switch.app`。
    fn current_bundle() -> Result<PathBuf, String> {
        let exe = std::env::current_exe().map_err(|e| format!("取不到程序路径：{e}"))?;
        let exe = exe.canonicalize().unwrap_or(exe);
        bundle_of(&exe).ok_or_else(|| format!("不是从 .app 运行的：{}", exe.display()))
    }

    fn bundle_of(exe: &Path) -> Option<PathBuf> {
        let app = exe.parent()?.parent()?.parent()?;
        let ok = app.extension().is_some_and(|e| e == "app")
            && exe.parent()?.ends_with("Contents/MacOS")
            // 直接从 dmg 里打开，或者被系统隔离到随机路径运行的，替换了也没用
            && !app.starts_with("/Volumes")
            && !app.to_string_lossy().contains("/AppTranslocation/");
        ok.then(|| app.to_path_buf())
    }

    fn stage_and_swap(dmg: &Path, app: &Path) -> Result<(), String> {
        let dir = app.parent().ok_or("应用路径不对")?;
        let name = app.file_name().ok_or("应用路径不对")?.to_string_lossy();
        // 放在旧应用同一目录：顺便验证有写权限，替换时是同一个磁盘上的改名
        let staged = dir.join(format!(".{name}.update"));
        let _ = std::fs::remove_dir_all(&staged);
        std::fs::create_dir(&staged).map_err(|e| format!("{} 没有写权限：{e}", dir.display()))?;
        let new_app = staged.join(&*name);
        let res = copy_from_dmg(dmg, &new_app).and_then(|()| verify(&new_app));
        if let Err(e) = res {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(e);
        }
        spawn_swap(app, &target_path(app), &new_app, &staged, dmg)
    }

    /// 新版本放到哪里：原来叫 `OT Switch.app` 的（0.0.7 及以前），换成 `AI Switch.app`，
    /// 目标位置已有别的应用时保持原名；其它名字（用户自己改过的）不动。
    fn target_path(app: &Path) -> PathBuf {
        let renamed = app.with_file_name(APP_FILE);
        if app.file_name().is_some_and(|n| n == LEGACY_APP_FILE) && !renamed.exists() {
            renamed
        } else {
            app.to_path_buf()
        }
    }

    /// 挂载 dmg，把里面唯一的 `.app` 拷到 `dest`，卸载。
    fn copy_from_dmg(dmg: &Path, dest: &Path) -> Result<(), String> {
        let mnt = std::env::temp_dir().join(format!("ot-switch-update-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&mnt);
        run(Command::new("hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-quiet",
                "-mountpoint",
            ])
            .arg(&mnt)
            .arg(dmg))
        .map_err(|e| format!("挂载安装包失败：{e}"))?;
        let res = (|| {
            let src = std::fs::read_dir(&mnt)
                .map_err(|e| format!("读取安装包失败：{e}"))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "app"))
                .ok_or("安装包里没有找到应用")?;
            run(Command::new("ditto").arg(&src).arg(dest))
                .map_err(|e| format!("拷贝新版本失败：{e}"))
        })();
        let _ = run(Command::new("hdiutil")
            .args(["detach", "-quiet", "-force"])
            .arg(&mnt));
        let _ = std::fs::remove_dir(&mnt);
        res
    }

    /// 新版本必须是本应用，签名完整（ad-hoc 签名也会校验文件有没有被改过）。
    fn verify(app: &Path) -> Result<(), String> {
        let id = output(
            Command::new("/usr/libexec/PlistBuddy")
                .args(["-c", "Print :CFBundleIdentifier"])
                .arg(app.join("Contents/Info.plist")),
        )
        .map_err(|e| format!("读取新版本信息失败：{e}"))?;
        if id.trim() != BUNDLE_ID {
            return Err(format!("安装包里的应用不是 AI Switch（{}）", id.trim()));
        }
        run(Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(app))
        .map_err(|e| format!("新版本签名校验失败：{e}"))
    }

    /// 替换脚本：等本进程退出（最多 30 秒），旧应用改名备份 → 新应用改名到目标位置（通常就是原位置，
    /// 旧名 OT Switch 时换成 AI Switch），失败就还原；最后打开应用。
    const SWAP: &str = r#"pid=$1 app=$2 target=$3 new=$4 staged=$5 dmg=$6
    i=0
    while kill -0 "$pid" 2>/dev/null && [ $i -lt 150 ]; do sleep 0.2; i=$((i+1)); done
    bak="$staged/old.app"
    if mv "$app" "$bak"; then
      if mv "$new" "$target"; then rm -f "$dmg"; app=$target; else mv "$bak" "$app"; fi
    fi
    rm -rf "$staged"
    open "$app"
    "#;

    fn spawn_swap(
        app: &Path,
        target: &Path,
        new_app: &Path,
        staged: &Path,
        dmg: &Path,
    ) -> Result<(), String> {
        Command::new("/bin/sh")
            .args(["-c", SWAP, "ot-switch-update"])
            .arg(std::process::id().to_string())
            .args([app, target, new_app, staged, dmg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| format!("启动安装进程失败：{e}"))
    }

    fn run(cmd: &mut Command) -> Result<(), String> {
        output(cmd).map(drop)
    }

    fn output(cmd: &mut Command) -> Result<String, String> {
        let out = cmd
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn bundle_path() {
            let b = |p: &str| bundle_of(Path::new(p));
            assert_eq!(
                b("/Applications/OT Switch.app/Contents/MacOS/ot-switch"),
                Some(PathBuf::from("/Applications/OT Switch.app"))
            );
            assert_eq!(
                b("/Users/a/Applications/OT Switch.app/Contents/MacOS/ot-switch"),
                Some(PathBuf::from("/Users/a/Applications/OT Switch.app"))
            );
            // cargo run
            assert_eq!(b("/Users/a/ot-switch/target/debug/ot-switch"), None);
            // 直接从 dmg 里运行
            assert_eq!(
                b("/Volumes/OT Switch/OT Switch.app/Contents/MacOS/ot-switch"),
                None
            );
            // 被系统隔离到随机路径
            assert_eq!(
                b(
                    "/private/var/folders/x/T/AppTranslocation/ABC/d/OT Switch.app/Contents/MacOS/ot-switch"
                ),
                None
            );
        }

        #[test]
        fn legacy_name_is_renamed() {
            let dir = std::env::temp_dir().join(format!("ot-switch-rename-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let old = dir.join("OT Switch.app");
            assert_eq!(target_path(&old), dir.join("AI Switch.app"));
            // 已经叫 AI Switch、或者用户改过名：不动
            assert_eq!(
                target_path(&dir.join("AI Switch.app")),
                dir.join("AI Switch.app")
            );
            assert_eq!(
                target_path(&dir.join("My Switch.app")),
                dir.join("My Switch.app")
            );
            // 目标位置已有 AI Switch.app：保持原名，不覆盖
            std::fs::create_dir_all(dir.join("AI Switch.app")).unwrap();
            assert_eq!(target_path(&old), old);
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// 真实流程（不起替换进程）：`OT_SWITCH_TEST_DMG=<dmg> cargo test install_real -- --ignored`，
        /// 挂载、拷出、校验新版本。
        #[test]
        #[ignore]
        fn install_real() {
            let dmg =
                PathBuf::from(std::env::var("OT_SWITCH_TEST_DMG").expect("OT_SWITCH_TEST_DMG"));
            let dir = std::env::temp_dir().join("ot-switch-install-test");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let app = dir.join("AI Switch.app");
            copy_from_dmg(&dmg, &app).expect("copy");
            verify(&app).expect("verify");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

// ---------------------------------------------------------------- Windows
//
// Windows 版是一个直接运行的 exe，文件名带版本号：`AI-Switch-<版本>-<渠道>.exe`。
// 正在运行的 exe 不能删除、不能覆盖，但可以改名：
// 1. 把当前 exe 改名为 `<名字>.old`；
// 2. 把下载好的新 exe 放到同一目录。当前文件名还是我们发布时的名字（带版本号）时，新文件用新版本的名字
//    （`AI-Switch-0.0.10-opentoken.exe` → `AI-Switch-0.0.11-opentoken.exe`）；用户自己改过名的保持原名；
//    出错就改回去；
// 3. 打开新 exe，界面退出；
// 4. 新版本启动时删掉留下的 `.old`（见 [`cleanup_old`]）。
// 文件改名后，固定到任务栏 / 开始菜单的旧快捷方式会失效，需要重新固定。
// 当前 exe 所在目录没有写权限（比如装在 Program Files）时退回老办法：在资源管理器里选中下载好的新 exe，让用户自己替换。

/// 准备安装：成功时新版本已经启动，调用方随后退出应用即可。
#[cfg(windows)]
pub fn install(new_exe: &Path) -> Result<Installed, String> {
    let cur = std::env::current_exe().map_err(|e| format!("取不到程序路径：{e}"))?;
    match swap_exe(new_exe, &cur) {
        Ok(_) => Ok(Installed::Relaunch),
        Err(e) => {
            eprintln!("[update] 无法自动替换，改为打开安装包所在位置：{e}");
            Command::new("explorer")
                .arg(format!("/select,{}", new_exe.display()))
                .spawn()
                .map_err(|e| format!("打开安装包位置失败：{e}"))?;
            Ok(Installed::OpenedDmg)
        }
    }
}

/// 是不是我们发布时的文件名：`AI-Switch-<数字.数字…>-<字母>.exe`（不区分大小写）。
#[cfg(any(windows, test))]
fn is_release_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("ai-switch-").and_then(|r| r.strip_suffix(".exe")) else {
        return false;
    };
    let Some((ver, channel)) = rest.rsplit_once('-') else { return false };
    !ver.is_empty()
        && ver.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && !channel.is_empty()
        && channel.bytes().all(|b| b.is_ascii_lowercase())
}

/// 新版本放在哪里：当前文件名是发布时的名字、新文件名也是，就用新文件名（版本号跟着变）；
/// 否则（用户改过名、或同名文件已被别的东西占着）保持当前文件名。
#[cfg(any(windows, test))]
fn target_exe(cur: &Path, new_exe: &Path) -> PathBuf {
    let name = |p: &Path| p.file_name().and_then(|n| n.to_str()).map(str::to_string);
    match (name(cur), name(new_exe)) {
        (Some(c), Some(n)) if is_release_name(&c) && is_release_name(&n) => {
            let t = cur.with_file_name(&n);
            if t == cur || !t.exists() || same_file(&t, new_exe) { t } else { cur.to_path_buf() }
        }
        _ => cur.to_path_buf(),
    }
}

#[cfg(any(windows, test))]
fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// 换上新 exe 并启动：旧的改名 `.old`，新的放到目标位置（见 [`target_exe`]），再打开。失败时尽量还原。
/// 返回新版本的路径。
#[cfg(any(windows, test))]
fn swap_exe(new_exe: &Path, cur: &Path) -> Result<PathBuf, String> {
    let target = target_exe(cur, new_exe);
    // 新文件刚好下载到了目标位置（exe 本来就放在「下载」目录）：不用再拷
    let in_place = same_file(&target, new_exe);
    let old = old_path(cur);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(cur, &old).map_err(|e| format!("{} 没有写权限：{e}", cur.display()))?;
    if !in_place && let Err(e) = std::fs::copy(new_exe, &target) {
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::rename(&old, cur);
        return Err(format!("拷贝新版本失败：{e}"));
    }
    #[cfg(windows)]
    if let Err(e) = Command::new(&target).spawn() {
        if !in_place {
            let _ = std::fs::remove_file(&target);
        }
        let _ = std::fs::rename(&old, cur);
        return Err(format!("启动新版本失败：{e}"));
    }
    if !in_place {
        let _ = std::fs::remove_file(new_exe);
    }
    Ok(target)
}

#[cfg(any(windows, test))]
fn old_path(exe: &Path) -> PathBuf {
    let mut s = exe.as_os_str().to_owned();
    s.push(".old");
    PathBuf::from(s)
}

/// 启动时删掉上次更新留下的旧版本：同目录里的 `<本程序>.old`，以及发布名的 `AI-Switch-*.exe.old`
/// （更新时文件名跟着版本号变了，旧文件名和现在的不一样）。旧进程可能还没完全退出，删不掉就等下次。
#[cfg(windows)]
pub fn cleanup_old() {
    let Ok(cur) = std::env::current_exe() else { return };
    let Some(dir) = cur.parent() else { return };
    for _ in 0..10 {
        let left: Vec<PathBuf> = leftovers(dir, &cur).into_iter().filter(|p| std::fs::remove_file(p).is_err()).collect();
        if left.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

#[cfg(any(windows, test))]
fn leftovers(dir: &Path, cur: &Path) -> Vec<PathBuf> {
    let own = old_path(cur);
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    *p == own
                        || p.file_name()
                            .and_then(|n| n.to_str())
                            .and_then(|n| n.strip_suffix(".old"))
                            .is_some_and(is_release_name)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod win_tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ot-switch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dl")).unwrap();
        dir
    }

    #[test]
    fn release_names() {
        assert!(is_release_name("AI-Switch-0.0.10-opentoken.exe"));
        assert!(is_release_name("ai-switch-1.2-dktoken.EXE"));
        assert!(!is_release_name("AI-Switch.exe"));
        assert!(!is_release_name("AI-Switch-0.0.10-opentoken (1).exe"));
        assert!(!is_release_name("我的 AI-Switch-0.0.10-opentoken.exe"));
        assert!(!is_release_name("AI-Switch-x-opentoken.exe"));
    }

    /// 发布名：更新后文件名跟着版本号变，旧文件留成 .old 等新版本启动时删
    #[test]
    fn swap_renames_release_file() {
        let dir = tmp("swap");
        let cur = dir.join("AI-Switch-0.0.10-opentoken.exe");
        let new = dir.join("dl").join("AI-Switch-0.0.11-opentoken.exe");
        std::fs::write(&cur, b"v10").unwrap();
        std::fs::write(&new, b"v11").unwrap();
        let t = swap_exe(&new, &cur).unwrap();
        assert_eq!(t, dir.join("AI-Switch-0.0.11-opentoken.exe"));
        assert_eq!(std::fs::read(&t).unwrap(), b"v11");
        assert!(!cur.exists() && !new.exists());
        assert_eq!(leftovers(&dir, &t), vec![dir.join("AI-Switch-0.0.10-opentoken.exe.old")]);
        // 再更新一次
        let new = dir.join("dl").join("AI-Switch-0.0.12-opentoken.exe");
        std::fs::write(&new, b"v12").unwrap();
        let t2 = swap_exe(&new, &t).unwrap();
        assert_eq!(t2, dir.join("AI-Switch-0.0.12-opentoken.exe"));
        let mut left = leftovers(&dir, &t2);
        left.sort();
        assert_eq!(left.len(), 2);
        // 新文件不存在：还原
        assert!(swap_exe(&dir.join("dl").join("AI-Switch-0.0.13-opentoken.exe"), &t2).is_err());
        assert_eq!(std::fs::read(&t2).unwrap(), b"v12");
        assert!(!dir.join("AI-Switch-0.0.13-opentoken.exe").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 用户改过名：保持原名
    #[test]
    fn swap_keeps_custom_name() {
        let dir = tmp("custom");
        let cur = dir.join("AI Switch.exe");
        let new = dir.join("dl").join("AI-Switch-0.0.11-opentoken.exe");
        std::fs::write(&cur, b"v10").unwrap();
        std::fs::write(&new, b"v11").unwrap();
        assert_eq!(swap_exe(&new, &cur).unwrap(), cur);
        assert_eq!(std::fs::read(&cur).unwrap(), b"v11");
        assert_eq!(leftovers(&dir, &cur), vec![dir.join("AI Switch.exe.old")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// exe 本来就放在「下载」目录：新版本刚好下载到目标位置，直接用，不删
    #[test]
    fn swap_in_download_dir() {
        let dir = tmp("dl-dir");
        let cur = dir.join("AI-Switch-0.0.10-opentoken.exe");
        let new = dir.join("AI-Switch-0.0.11-opentoken.exe");
        std::fs::write(&cur, b"v10").unwrap();
        std::fs::write(&new, b"v11").unwrap();
        assert_eq!(swap_exe(&new, &cur).unwrap(), new);
        assert_eq!(std::fs::read(&new).unwrap(), b"v11");
        assert!(!cur.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 目标名已被别的文件占着：不覆盖，保持原名
    #[test]
    fn swap_does_not_clobber() {
        let dir = tmp("clobber");
        let cur = dir.join("AI-Switch-0.0.10-opentoken.exe");
        let other = dir.join("AI-Switch-0.0.11-opentoken.exe");
        let new = dir.join("dl").join("AI-Switch-0.0.11-opentoken.exe");
        std::fs::write(&cur, b"v10").unwrap();
        std::fs::write(&other, b"someone else").unwrap();
        std::fs::write(&new, b"v11").unwrap();
        assert_eq!(swap_exe(&new, &cur).unwrap(), cur);
        assert_eq!(std::fs::read(&other).unwrap(), b"someone else");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
