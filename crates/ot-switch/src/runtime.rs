//! 后台 tokio runtime。
//!
//! GPUI 自带事件循环，不提供 tokio reactor；opentoken-core 的网络请求（reqwest）
//! 必须跑在 tokio 上下文里。这里在独立线程池上建一个多线程 runtime，作为 GPUI
//! Global 保存，UI 侧通过 [`Tokio::run`] 派发任务。

use std::future::Future;

use gpui_kit::{App, Global};
use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinHandle;

pub struct Tokio(Runtime);

impl Global for Tokio {}

impl Tokio {
    /// 创建 runtime 并注册为 Global，须在打开窗口前调用。
    pub fn init(cx: &mut App) {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ot-tokio")
            .enable_all()
            .build()
            .expect("failed to start tokio runtime");
        cx.set_global(Tokio(runtime));
    }

    /// 在 tokio 的阻塞线程上跑一个 future。opentoken-core 的保存流程里夹着同步文件 IO
    /// （Codex 还会起子进程），不能占着 tokio 的工作线程；每个任务独占一个阻塞线程，
    /// 里面用 `block_on` 驱动，网络请求照样在这个 runtime 的 reactor 上。
    ///
    /// 返回的 `JoinHandle` 与执行器无关，可直接在 `cx.spawn` 的 async 块里 await，结果回到 UI 线程。
    pub fn run<F>(cx: &App, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = cx.global::<Tokio>().0.handle().clone();
        handle.spawn_blocking({
            let handle = handle.clone();
            move || handle.block_on(future)
        })
    }
}
