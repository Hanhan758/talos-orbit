//! 有界收集子进程的两个输出流。poll 和结算均有截止时间，不等待未关闭的管道。
use crate::Result;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const STDOUT_LIMIT: usize = 8 * 1024 * 1024;
const STDERR_LIMIT: usize = 64 * 1024;

pub fn spawn_in_new_session(cmd: &mut Command) -> Result<Child> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd.spawn()?)
}

/// 仅 ESRCH 证明进程组已不存在；权限不足、信号发送成功均不能证明结算。
fn group_gone(child: &Child) -> bool {
    let pgid = child.id() as libc::pid_t;
    pgid > 1
        && unsafe { libc::kill(-pgid, 0) } == -1
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

pub fn settle_process_group(child: &mut Child, grace: Duration) -> bool {
    let pgid = child.id() as libc::pid_t;
    if pgid <= 1 {
        return false;
    }
    for (signal, limit) in [
        (libc::SIGTERM, grace),
        (libc::SIGKILL, Duration::from_secs(2)),
    ] {
        if !group_gone(child) {
            unsafe {
                libc::kill(-pgid, signal);
            }
        }
        let start = Instant::now();
        loop {
            if matches!(child.try_wait(), Ok(Some(_))) && group_gone(child) {
                return true;
            }
            if start.elapsed() >= limit {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    false
}

fn nonblocking(stream: &impl AsRawFd) -> io::Result<()> {
    let fd = stream.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// 达到保留上限后仍继续排空，避免被子进程反压锁住。每轮限定读取量，保证另一流和取消信号及时处理。
fn drain(stream: &mut impl Read, buf: &mut Vec<u8>, limit: usize) -> io::Result<bool> {
    let mut block = [0; 16384];
    for _ in 0..32 {
        match stream.read(&mut block) {
            Ok(0) => return Ok(true),
            Ok(n) => buf.extend_from_slice(&block[..n.min(limit.saturating_sub(buf.len()))]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

pub fn run_supervised(
    cmd: &mut Command,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<SupervisedOutput> {
    run_supervised_limited(cmd, timeout, cancelled, STDOUT_LIMIT)
}

/// 大型版本索引调用者多保留一个字节，用于识别并拒绝截断的响应。
pub fn run_supervised_limited(
    cmd: &mut Command,
    timeout: Duration,
    cancelled: &AtomicBool,
    stdout_limit: usize,
) -> Result<SupervisedOutput> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(SupervisedOutput::Cancelled { settled: true });
    }
    let mut child = spawn_in_new_session(cmd)?;
    let start = Instant::now();
    let mut out = child.stdout.take().expect("stdout was piped");
    let mut err = child.stderr.take().expect("stderr was piped");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut done = (false, false);
    let pump = || -> io::Result<Option<Output>> {
        nonblocking(&out)?;
        nonblocking(&err)?;
        loop {
            if cancelled.load(Ordering::Acquire) || start.elapsed() >= timeout {
                return Ok(None);
            }
            if !done.0 {
                done.0 = drain(&mut out, &mut stdout, stdout_limit)?;
            }
            if !done.1 {
                done.1 = drain(&mut err, &mut stderr, STDERR_LIMIT)?;
            }
            if let Some(status) = child.try_wait()?
                && done == (true, true)
                && group_gone(&child)
            {
                return Ok(Some(Output {
                    status,
                    stdout,
                    stderr,
                }));
            }
            let mut fds = [
                libc::pollfd {
                    fd: if done.0 { -1 } else { out.as_raw_fd() },
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: if done.1 { -1 } else { err.as_raw_fd() },
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, 20) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    };
    let observed = pump();
    if let Ok(Some(output)) = observed {
        return Ok(SupervisedOutput::Finished(output));
    }
    let settled = settle_process_group(&mut child, Duration::from_millis(500));
    match observed {
        Err(e) if settled => Err(e.into()),
        Err(e) => Err(io::Error::new(e.kind(), format!("{e}（子进程组未完全结算）")).into()),
        _ if cancelled.load(Ordering::Acquire) => Ok(SupervisedOutput::Cancelled { settled }),
        _ => Ok(SupervisedOutput::TimedOut { settled }),
    }
}

pub enum SupervisedOutput {
    Finished(Output),
    Cancelled { settled: bool },
    TimedOut { settled: bool },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_pipes_drain_and_stderr_is_bounded() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c","/bin/dd if=/dev/zero bs=65536 count=8 2>/dev/null; /bin/dd if=/dev/zero bs=65536 count=8 >&2"]);
        let result = run_supervised(
            &mut command,
            Duration::from_secs(5),
            &AtomicBool::new(false),
        )
        .unwrap();
        let SupervisedOutput::Finished(out) = result else {
            panic!("blocked output")
        };
        assert!(out.status.success());
        assert_eq!(out.stdout.len(), 8 * 65536);
        assert_eq!(out.stderr.len(), STDERR_LIMIT);
    }

    #[test]
    fn cancelled_worker_is_not_spawned() {
        let mut cmd = Command::new("/nonexistent");
        assert!(matches!(
            run_supervised(&mut cmd, Duration::ZERO, &AtomicBool::new(true)).unwrap(),
            SupervisedOutput::Cancelled { settled: true }
        ));
    }

    #[test]
    fn exited_group_leader_does_not_count_as_settled() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "/bin/sleep 0.25 </dev/null >/dev/null 2>&1 & exit 0"]);
        let start = Instant::now();
        let res =
            run_supervised(&mut cmd, Duration::from_secs(5), &AtomicBool::new(false)).unwrap();
        assert!(matches!(res, SupervisedOutput::Finished(_)));
        assert!(start.elapsed() >= Duration::from_millis(210));
    }
}
