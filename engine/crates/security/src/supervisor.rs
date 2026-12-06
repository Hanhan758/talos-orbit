use crate::Result;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 在独立进程会话（setsid）中启动子命令，便于取消时干净回收整个子进程树
pub fn spawn_in_new_session(cmd: &mut Command) -> Result<Child> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd.spawn()?)
}

/// 结算整个子进程组：先 SIGTERM，宽限期内未退出则 SIGKILL
pub fn settle_process_group(child: &mut Child, grace: Duration) -> bool {
    let pgid = child.id() as libc::pid_t;
    if pgid <= 0 {
        return true;
    }
    unsafe {
        let _ = libc::kill(-pgid, libc::SIGTERM);
    }
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    unsafe {
        let _ = libc::kill(-pgid, libc::SIGKILL);
    }
    let kill_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < kill_deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

/// 运行受监督子命令，支持超时与外部取消信号
pub fn run_supervised(
    cmd: &mut Command,
    timeout: Duration,
    cancelled: &Arc<AtomicBool>,
) -> Result<SupervisedOutput> {
    let mut child = spawn_in_new_session(cmd)?;
    let start = Instant::now();

    loop {
        if cancelled.load(Ordering::SeqCst) {
            let settled = settle_process_group(&mut child, Duration::from_millis(500));
            return Ok(SupervisedOutput::Cancelled { settled });
        }
        if start.elapsed() > timeout {
            let settled = settle_process_group(&mut child, Duration::from_millis(500));
            return Ok(SupervisedOutput::TimedOut { settled });
        }
        if child.try_wait()?.is_some() {
            let output = child.wait_with_output()?;
            return Ok(SupervisedOutput::Finished(output));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub enum SupervisedOutput {
    Finished(Output),
    Cancelled { settled: bool },
    TimedOut { settled: bool },
}
