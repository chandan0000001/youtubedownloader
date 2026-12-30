use super::{SandboxCapabilities, SandboxProfile, SubprocessSandboxSpec};
use crate::models::IsolationMode;
use anyhow::Result;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub const ISOLATED_LOOPBACK_PROXY_PORT: u16 = 18080;

// Landlock syscall numbers (Linux x86_64 / arm64 generic uapi)
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;

const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

// Landlock FS access flags (ABI v1..v5)
const LL_EXECUTE: u64 = 1 << 0;
const LL_WRITE_FILE: u64 = 1 << 1;
const LL_READ_FILE: u64 = 1 << 2;
const LL_READ_DIR: u64 = 1 << 3;
const LL_REMOVE_DIR: u64 = 1 << 4;
const LL_REMOVE_FILE: u64 = 1 << 5;
const LL_MAKE_CHAR: u64 = 1 << 6;
const LL_MAKE_DIR: u64 = 1 << 7;
const LL_MAKE_REG: u64 = 1 << 8;
const LL_MAKE_SOCK: u64 = 1 << 9;
const LL_MAKE_FIFO: u64 = 1 << 10;
const LL_MAKE_BLOCK: u64 = 1 << 11;
const LL_MAKE_SYM: u64 = 1 << 12;
const LL_REFER: u64 = 1 << 13;
const LL_TRUNCATE: u64 = 1 << 14;
const LL_IOCTL_DEV: u64 = 1 << 15;

#[repr(C)]
struct LandlockRulesetAttr {
    handled_access_fs: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LandlockPathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

pub fn probe_landlock_abi() -> Option<i32> {
    let ver = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            std::ptr::null::<libc::c_void>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    if ver >= 1 {
        Some(ver as i32)
    } else {
        None
    }
}

pub fn probe_user_netns_support() -> bool {
    unsafe {
        let pid = libc::fork();
        if pid < 0 {
            return false;
        }
        if pid == 0 {
            if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) == 0 {
                libc::_exit(0);
            } else {
                libc::_exit(1);
            }
        }
        let mut status: libc::c_int = 0;
        loop {
            let waited = libc::waitpid(pid, &mut status, 0);
            if waited < 0 && *libc::__errno_location() == libc::EINTR {
                continue;
            }
            break;
        }
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
    }
}

fn max_handled_access_for_abi(abi: i32) -> u64 {
    let mut mask = LL_EXECUTE
        | LL_WRITE_FILE
        | LL_READ_FILE
        | LL_READ_DIR
        | LL_REMOVE_DIR
        | LL_REMOVE_FILE
        | LL_MAKE_CHAR
        | LL_MAKE_DIR
        | LL_MAKE_REG
        | LL_MAKE_SOCK
        | LL_MAKE_FIFO
        | LL_MAKE_BLOCK
        | LL_MAKE_SYM;
    if abi >= 2 {
        mask |= LL_REFER;
    }
    if abi >= 3 {
        mask |= LL_TRUNCATE;
    }
    if abi >= 5 {
        mask |= LL_IOCTL_DEV;
    }
    mask
}

fn add_path_rule_raw(ruleset_fd: i32, path_cstr: &CStrEntry, handled_mask: u64, rw: bool) {
    let fd = unsafe { libc::open(path_cstr.cstr.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return;
    }

    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        unsafe { libc::close(fd) };
        return;
    }

    let is_dir = (st.st_mode & libc::S_IFMT) == libc::S_IFDIR;
    let allowed = if is_dir {
        if rw {
            handled_mask
        } else {
            (LL_EXECUTE | LL_READ_FILE | LL_READ_DIR) & handled_mask
        }
    } else if rw {
        (LL_READ_FILE | LL_WRITE_FILE | LL_TRUNCATE) & handled_mask
    } else {
        (LL_EXECUTE | LL_READ_FILE) & handled_mask
    };

    if allowed != 0 {
        let attr = LandlockPathBeneathAttr {
            allowed_access: allowed,
            parent_fd: fd,
        };
        unsafe {
            libc::syscall(
                SYS_LANDLOCK_ADD_RULE,
                ruleset_fd,
                LANDLOCK_RULE_PATH_BENEATH,
                &attr as *const LandlockPathBeneathAttr,
                0u32,
            );
        }
    }
    unsafe { libc::close(fd) };
}

#[derive(Clone)]
struct CStrEntry {
    cstr: CString,
    rw: bool,
}

fn collect_landlock_entries(
    spec: &SubprocessSandboxSpec,
    program_path: Option<&Path>,
) -> Vec<CStrEntry> {
    let mut raw_ro: Vec<PathBuf> = vec![
        PathBuf::from("/usr"),
        PathBuf::from("/bin"),
        PathBuf::from("/sbin"),
        PathBuf::from("/lib"),
        PathBuf::from("/lib64"),
        PathBuf::from("/etc"),
        PathBuf::from("/opt"),
        PathBuf::from("/proc"),
        PathBuf::from("/sys"),
    ];

    // Allow binary parent (e.g. ~/.local/bin, ~/.cargo/bin, pyenv) read-only
    if let Some(prog) = program_path {
        if let Some(parent) = prog.parent() {
            raw_ro.push(parent.to_path_buf());
        }
        raw_ro.push(prog.to_path_buf());
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_env) {
            raw_ro.push(p);
        }
    }
    if let Some(home) = dirs::home_dir() {
        for sub in [".local", ".pyenv", ".cache/yt-dlp"] {
            let candidate = home.join(sub);
            if candidate.exists() {
                raw_ro.push(candidate);
            }
        }
    }
    for p in &spec.readonly_paths {
        raw_ro.push(p.clone());
    }

    let mut out = Vec::new();
    for p in raw_ro {
        if p.exists() {
            if let Ok(c) = CString::new(p.as_os_str().as_bytes()) {
                out.push(CStrEntry { cstr: c, rw: false });
            }
        }
    }

    // Device null / zero / random read+write safely without exposing real disks
    for dev in ["/dev/null", "/dev/zero", "/dev/urandom", "/dev/random"] {
        if let Ok(c) = CString::new(dev) {
            out.push(CStrEntry { cstr: c, rw: true });
        }
    }

    // Strictly confine subprocess writable workspace to its private staging dir ONLY
    if let Ok(c) = CString::new(spec.stage_dir.as_os_str().as_bytes()) {
        out.push(CStrEntry { cstr: c, rw: true });
    }

    out
}

pub fn attach_linux_pre_exec(
    cmd: &mut Command,
    spec: &SubprocessSandboxSpec,
    program_path: Option<&Path>,
    caps: &SandboxCapabilities,
) -> Result<()> {
    let abi = caps.landlock_abi;
    let use_netns = caps.user_netns_supported;
    let ll_entries = collect_landlock_entries(spec, program_path);

    let bridge_unix_cstr: Option<CString> = match &spec.profile {
        SandboxProfile::NetworkProxyOnly { unix_bridge_path } if use_netns => {
            Some(CString::new(unix_bridge_path.as_os_str().as_bytes())?)
        }
        _ => None,
    };

    let strict = spec.mode == IsolationMode::Strict;
    let orig_uid = unsafe { libc::geteuid() };
    let orig_gid = unsafe { libc::getegid() };

    unsafe {
        cmd.pre_exec(move || {
            // Dedicated process group so teardown kills yt-dlp + ffmpeg + relay cleanly
            libc::setpgid(0, 0);

            if use_netns {
                if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                setup_uid_gid_map(orig_uid, orig_gid);

                if let Some(ref sock_cstr) = bridge_unix_cstr {
                    bring_up_loopback_iface()?;
                    spawn_loopback_to_unix_bridge(sock_cstr)?;
                }
            } else if strict {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Strict isolation refused without user+net namespace",
                ));
            }

            if let Some(ver) = abi {
                apply_landlock(ver, &ll_entries, strict)?;
            }

            Ok(())
        });
    }

    Ok(())
}

fn write_proc_file(path: &[u8], data: &[u8]) {
    let fd = unsafe {
        libc::open(
            path.as_ptr() as *const libc::c_char,
            libc::O_WRONLY | libc::O_CLOEXEC,
        )
    };
    if fd >= 0 {
        let _ = unsafe { libc::write(fd, data.as_ptr() as *const libc::c_void, data.len()) };
        unsafe { libc::close(fd) };
    }
}

fn setup_uid_gid_map(orig_uid: u32, orig_gid: u32) {
    write_proc_file(b"/proc/self/setgroups\0", b"deny");
    // Format decimal strings using tiny stack buffers (async-signal-safe, zero allocs)
    let mut uid_buf = [0u8; 64];
    let uid_len = fmt_id_map(&mut uid_buf, orig_uid);
    write_proc_file(b"/proc/self/uid_map\0", &uid_buf[..uid_len]);

    let mut gid_buf = [0u8; 64];
    let gid_len = fmt_id_map(&mut gid_buf, orig_gid);
    write_proc_file(b"/proc/self/gid_map\0", &gid_buf[..gid_len]);
}

fn fmt_id_map(buf: &mut [u8; 64], id: u32) -> usize {
    buf[0] = b'0';
    buf[1] = b' ';
    let mut pos = 2;
    let mut digits = [0u8; 16];
    let mut n = id;
    let mut dlen = 0;
    if n == 0 {
        digits[0] = b'0';
        dlen = 1;
    } else {
        while n > 0 {
            digits[dlen] = b'0' + (n % 10) as u8;
            n /= 10;
            dlen += 1;
        }
    }
    for i in (0..dlen).rev() {
        buf[pos] = digits[i];
        pos += 1;
    }
    buf[pos] = b' ';
    buf[pos + 1] = b'1';
    pos + 2
}

fn bring_up_loopback_iface() -> std::io::Result<()> {
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }

    // Bring up "lo" inside the fresh CLONE_NEWNET namespace
    let mut ifr: libc::ifreq = unsafe { std::mem::zeroed() };
    ifr.ifr_name[0] = b'l' as libc::c_char;
    ifr.ifr_name[1] = b'o' as libc::c_char;

    let rc = unsafe {
        let mut flags_rc = libc::ioctl(fd, libc::SIOCGIFFLAGS as _, &mut ifr);
        if flags_rc == 0 {
            ifr.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as i16;
            flags_rc = libc::ioctl(fd, libc::SIOCSIFFLAGS as _, &mut ifr);
        }
        flags_rc
    };
    unsafe { libc::close(fd) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Close all inherited descriptors in the forked bridge child except `keep_fd` and rebind
/// stdin/stdout/stderr to `/dev/null`. Must remain strictly async-signal-safe (zero heap allocs).
/// Closing everything prevents holding Rust's internal `Command::spawn` O_CLOEXEC error pipe
/// or parent `stdout`/`stderr` pipes open (which otherwise deadlocks `Command::spawn` in `recv`).
unsafe fn detach_bridge_fds(keep_fd: i32) {
    let devnull = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
    if devnull >= 0 {
        let _ = libc::dup2(devnull, libc::STDIN_FILENO);
        let _ = libc::dup2(devnull, libc::STDOUT_FILENO);
        let _ = libc::dup2(devnull, libc::STDERR_FILENO);
        if devnull > 2 {
            libc::close(devnull);
        }
    } else {
        libc::close(libc::STDIN_FILENO);
        libc::close(libc::STDOUT_FILENO);
        libc::close(libc::STDERR_FILENO);
    }

    let mut ranged = true;
    if keep_fd > 3
        && libc::syscall(
            libc::SYS_close_range,
            3usize,
            (keep_fd - 1) as usize,
            0usize,
        ) != 0
    {
        ranged = false;
    }
    if ranged {
        let start = if keep_fd >= 3 {
            (keep_fd + 1) as usize
        } else {
            3usize
        };
        if libc::syscall(libc::SYS_close_range, start, u32::MAX as usize, 0usize) != 0 {
            ranged = false;
        }
    }

    if !ranged {
        let mut rl: libc::rlimit = std::mem::zeroed();
        let max_fd = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
            (rl.rlim_cur as i32).clamp(256, 65536)
        } else {
            4096
        };
        for fd in 3..max_fd {
            if fd != keep_fd {
                libc::close(fd);
            }
        }
    }
}

/// Spawn a child relay inside the same isolated network namespace & process group that
/// forwards `127.0.0.1:18080` to the host's AF_UNIX SSRF proxy socket. Dies automatically
/// via `PR_SET_PDEATHSIG` (and parent-PID watchdog) when the exec'd subprocess terminates.
fn spawn_loopback_to_unix_bridge(sock_cstr: &CString) -> std::io::Result<()> {
    let mut pipefd = [0i32; 2];
    if unsafe { libc::pipe2(pipefd.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let parent_pid = unsafe { libc::getpid() };

    let bridge_pid = unsafe { libc::fork() };
    if bridge_pid < 0 {
        let err = std::io::Error::last_os_error();
        unsafe {
            libc::close(pipefd[0]);
            libc::close(pipefd[1]);
        }
        return Err(err);
    }

    if bridge_pid == 0 {
        // Bridge process
        unsafe {
            libc::close(pipefd[0]);
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            // Guard against the classic fork->prctl race where parent exits before prctl runs
            if libc::getppid() != parent_pid {
                libc::close(pipefd[1]);
                libc::_exit(1);
            }
            detach_bridge_fds(pipefd[1]);
            run_async_signal_safe_tcp_to_unix_relay(sock_cstr, pipefd[1], parent_pid);
            libc::_exit(0);
        }
    }

    // Subprocess continues after waiting for relay socket readiness byte
    unsafe { libc::close(pipefd[1]) };
    let mut ready = [0u8; 1];
    loop {
        let r = unsafe { libc::read(pipefd[0], ready.as_mut_ptr() as *mut libc::c_void, 1) };
        if r < 0 && unsafe { *libc::__errno_location() } == libc::EINTR {
            continue;
        }
        unsafe { libc::close(pipefd[0]) };
        if r <= 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "Isolated proxy bridge failed to bind loopback listener",
            ));
        }
        return Ok(());
    }
}

unsafe fn run_async_signal_safe_tcp_to_unix_relay(
    sock_cstr: &CString,
    ready_fd: i32,
    parent_pid: libc::pid_t,
) {
    let srv = libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_NONBLOCK, 0);
    if srv < 0 {
        libc::close(ready_fd);
        libc::_exit(1);
    }
    let one: i32 = 1;
    libc::setsockopt(
        srv,
        libc::SOL_SOCKET,
        libc::SO_REUSEADDR,
        &one as *const i32 as *const libc::c_void,
        std::mem::size_of::<i32>() as libc::socklen_t,
    );
    let addr = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: ISOLATED_LOOPBACK_PROXY_PORT.to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from_be_bytes([127, 0, 0, 1]).to_be(),
        },
        sin_zero: [0; 8],
    };
    if libc::bind(
        srv,
        &addr as *const libc::sockaddr_in as *const libc::sockaddr,
        std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
    ) != 0
        || libc::listen(srv, 128) != 0
    {
        libc::close(srv);
        libc::close(ready_fd);
        libc::_exit(1);
    }

    let b = b'R';
    let _ = libc::write(ready_fd, &b as *const u8 as *const libc::c_void, 1);
    libc::close(ready_fd);

    // Simple fixed-table nonblocking poll() relay (zero heap allocation after fork!)
    const MAX_PAIRS: usize = 64;
    #[derive(Clone, Copy)]
    struct Pair {
        c_fd: i32,
        u_fd: i32,
        c_eof: bool,
        u_eof: bool,
    }
    let mut pairs = [Pair {
        c_fd: -1,
        u_fd: -1,
        c_eof: false,
        u_eof: false,
    }; MAX_PAIRS];
    let mut fds = [libc::pollfd {
        fd: -1,
        events: 0,
        revents: 0,
    }; 1 + MAX_PAIRS * 2];
    let mut buf = [0u8; 8192];

    loop {
        if libc::getppid() != parent_pid {
            break;
        }
        let mut nfds = 0usize;
        fds[nfds] = libc::pollfd {
            fd: srv,
            events: libc::POLLIN,
            revents: 0,
        };
        nfds += 1;

        let mut pair_map = [usize::MAX; 1 + MAX_PAIRS * 2];
        for (idx, p) in pairs.iter().enumerate() {
            if p.c_fd >= 0 && p.u_fd >= 0 {
                if !p.c_eof {
                    fds[nfds] = libc::pollfd {
                        fd: p.c_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    pair_map[nfds] = idx;
                    nfds += 1;
                }

                if !p.u_eof {
                    fds[nfds] = libc::pollfd {
                        fd: p.u_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    pair_map[nfds] = idx;
                    nfds += 1;
                }
            }
        }

        let pr = libc::poll(fds.as_mut_ptr(), nfds as libc::nfds_t, 1000);
        if pr < 0 {
            if *libc::__errno_location() == libc::EINTR {
                continue;
            }
            break;
        }
        if pr == 0 {
            continue;
        }

        if (fds[0].revents & libc::POLLIN) != 0 {
            loop {
                let c_fd = libc::accept(srv, std::ptr::null_mut(), std::ptr::null_mut());
                if c_fd < 0 {
                    break;
                }
                let u_fd = connect_unix_cstr(sock_cstr);
                if u_fd < 0 {
                    libc::close(c_fd);
                    continue;
                }
                if let Some(slot) = pairs.iter_mut().find(|p| p.c_fd < 0) {
                    *slot = Pair {
                        c_fd,
                        u_fd,
                        c_eof: false,
                        u_eof: false,
                    };
                } else {
                    libc::close(c_fd);
                    libc::close(u_fd);
                }
            }
        }

        for i in 1..nfds {
            let rev = fds[i].revents;
            if rev == 0 {
                continue;
            }
            let pidx = pair_map[i];
            if pidx >= MAX_PAIRS {
                continue;
            }
            let p = &mut pairs[pidx];
            if p.c_fd < 0 || p.u_fd < 0 {
                continue;
            }
            let from_client = fds[i].fd == p.c_fd;
            let (src, dst) = if from_client {
                (p.c_fd, p.u_fd)
            } else {
                (p.u_fd, p.c_fd)
            };

            if (rev & libc::POLLERR) != 0 && (rev & libc::POLLIN) == 0 {
                libc::close(p.c_fd);
                libc::close(p.u_fd);
                p.c_fd = -1;
                p.u_fd = -1;
                continue;
            }

            if (rev & (libc::POLLIN | libc::POLLHUP)) != 0 {
                let n = libc::read(src, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
                if n == 0 {
                    if from_client {
                        p.c_eof = true;
                    } else {
                        p.u_eof = true;
                    }
                    let _ = libc::shutdown(dst, libc::SHUT_WR);
                    if p.c_eof && p.u_eof {
                        libc::close(p.c_fd);
                        libc::close(p.u_fd);
                        p.c_fd = -1;
                        p.u_fd = -1;
                    }
                } else if n < 0 {
                    let err = *libc::__errno_location();
                    if err == libc::EINTR || err == libc::EAGAIN {
                        continue;
                    }
                    libc::close(p.c_fd);
                    libc::close(p.u_fd);
                    p.c_fd = -1;
                    p.u_fd = -1;
                } else {
                    let mut written = 0isize;
                    while written < n {
                        let w = libc::write(
                            dst,
                            buf[written as usize..].as_ptr() as *const libc::c_void,
                            (n - written) as usize,
                        );
                        if w < 0 {
                            if *libc::__errno_location() == libc::EINTR
                                || *libc::__errno_location() == libc::EAGAIN
                            {
                                continue;
                            }
                            libc::close(p.c_fd);
                            libc::close(p.u_fd);
                            p.c_fd = -1;
                            p.u_fd = -1;
                            break;
                        }
                        written += w;
                    }
                }
            }
        }
    }
    for p in &mut pairs {
        if p.c_fd >= 0 {
            libc::close(p.c_fd);
            p.c_fd = -1;
        }
        if p.u_fd >= 0 {
            libc::close(p.u_fd);
            p.u_fd = -1;
        }
    }
    libc::close(srv);
}

unsafe fn connect_unix_cstr(sock_cstr: &CString) -> i32 {
    let bytes = sock_cstr.as_bytes();
    let mut sun: libc::sockaddr_un = std::mem::zeroed();
    if bytes.len() >= sun.sun_path.len() {
        return -1;
    }
    sun.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, &b) in bytes.iter().enumerate() {
        sun.sun_path[i] = b as libc::c_char;
    }
    let u_fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
    if u_fd < 0 {
        return -1;
    }
    let len = (std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    if libc::connect(
        u_fd,
        &sun as *const libc::sockaddr_un as *const libc::sockaddr,
        len,
    ) != 0
    {
        libc::close(u_fd);
        return -1;
    }
    u_fd
}

fn apply_landlock(abi: i32, entries: &[CStrEntry], strict: bool) -> std::io::Result<()> {
    let handled = max_handled_access_for_abi(abi);
    let attr = LandlockRulesetAttr {
        handled_access_fs: handled,
    };
    let ruleset_fd = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            &attr as *const LandlockRulesetAttr,
            std::mem::size_of::<LandlockRulesetAttr>(),
            0u32,
        )
    } as i32;
    if ruleset_fd < 0 {
        if strict {
            return Err(std::io::Error::last_os_error());
        }
        return Ok(());
    }

    for entry in entries {
        add_path_rule_raw(ruleset_fd, entry, handled, entry.rw);
    }

    let rc = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
        let r = libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32);
        libc::close(ruleset_fd);
        r
    };
    if rc != 0 && strict {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
