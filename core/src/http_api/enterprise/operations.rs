//! Local operator counters. Never store request contents or user supplied tenant headers.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Metrics {
    tenants: Mutex<HashMap<String, Counters>>,
}

#[derive(Default)]
struct Counters {
    rejected: u64,
    retries: u64,
    waiting: BTreeMap<Instant, usize>,
}

pub(super) struct Wait(Arc<Metrics>, String, Instant);

impl Drop for Wait {
    fn drop(&mut self) {
        let mut entries = self.0.tenants.lock().unwrap();
        let queue = &mut entries.get_mut(&self.1).unwrap().waiting;
        let count = queue.get_mut(&self.2).unwrap();
        *count -= 1;
        if *count == 0 {
            queue.remove(&self.2);
        }
    }
}

impl Metrics {
    pub(super) fn wait(self: &Arc<Self>, tenant: &str) -> Wait {
        let now = Instant::now();
        let mut entries = self.tenants.lock().unwrap();
        *entries
            .entry(tenant.into())
            .or_default()
            .waiting
            .entry(now)
            .or_default() += 1;
        Wait(self.clone(), tenant.into(), now)
    }

    pub(super) fn retry(&self, tenant: &str) {
        self.tenants
            .lock()
            .unwrap()
            .entry(tenant.into())
            .or_default()
            .retries += 1;
    }

    pub(super) fn reject(&self, request_id: &str) {
        if let Some(tenant) = events::request_tenant(request_id) {
            self.tenants
                .lock()
                .unwrap()
                .entry(tenant)
                .or_default()
                .rejected += 1;
        }
    }

    #[cfg(target_os = "linux")]
    fn snapshot(&self) -> Value {
        let mut tenants = serde_json::Map::new();
        for (id, counts) in self.tenants.lock().unwrap().iter() {
            let oldest = counts
                .waiting
                .keys()
                .next()
                .map_or(0, |start| start.elapsed().as_millis());
            tenants.insert(
                id.clone(),
                json!({
                    "waiting": counts.waiting.values().sum::<usize>(), "oldest_wait_ms": oldest,
                    "rejected": counts.rejected, "retries": counts.retries
                }),
            );
        }
        for id in events::active_tenants() {
            let row = tenants.entry(id).or_insert_with(|| json!({}));
            row["active_requests"] = json!(row["active_requests"].as_u64().unwrap_or(0) + 1);
        }
        Value::Object(tenants)
    }
}

#[cfg(target_os = "linux")]
fn rotate(directory: &std::path::Path) -> std::io::Result<()> {
    use std::{fs, io::Write, os::unix::io::AsRawFd};
    let log = directory.join("enterprise.log");
    if fs::symlink_metadata(&log)?.len() < 50 * 1024 * 1024 {
        return Ok(());
    }
    // A full filesystem can reject every retry. Reserve the replacement
    // before advancing the archive generation so retries preserve history.
    let next = tempfile::NamedTempFile::new_in(directory)?;
    let file = fs::OpenOptions::new().append(true).open(next.path())?;
    for n in (1..5).rev() {
        let from = directory.join(format!("enterprise.log.{n}"));
        match fs::rename(from, directory.join(format!("enterprise.log.{}", n + 1))) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            other => other?,
        }
    }
    fs::rename(&log, directory.join("enterprise.log.1"))?;
    if let Err(error) = next.persist(&log) {
        let _ = fs::rename(directory.join("enterprise.log.1"), &log);
        return Err(error.error);
    }
    for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        // The file remains open for both atomic descriptor replacements.
        if unsafe { libc::dup2(file.as_raw_fd(), fd) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    writeln!(&file, "企业服务已重开日志")
}

// The abstract socket leaves no file in a stopped backup, including after a crash.
#[cfg(target_os = "linux")]
pub(super) fn monitor(
    directory: PathBuf,
    metrics: Arc<Metrics>,
    slots: Arc<Semaphore>,
    limit: u16,
    stop: CancellationToken,
) -> Result<std::thread::JoinHandle<()>> {
    use std::{
        io::Write,
        os::{
            linux::net::SocketAddrExt,
            unix::net::{SocketAddr, UnixListener},
        },
    };
    let name = format!("super-sag-{}", std::process::id());
    let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(name)?)?;
    listener.set_nonblocking(true)?;
    Ok(std::thread::Builder::new()
        .name("enterprise-ops".into())
        .spawn(move || {
            let mut log_ok = true;
            while !stop.is_cancelled() {
                if let Ok((mut stream, _)) = listener.accept() {
                    use std::os::fd::AsRawFd;
                    let mut peer = libc::ucred {
                        pid: 0,
                        uid: 0,
                        gid: 0,
                    };
                    let mut len = std::mem::size_of_val(&peer) as libc::socklen_t;
                    // SO_PEERCRED is supplied by Linux, never by the connecting process.
                    let same_user = unsafe {
                        libc::getsockopt(
                            stream.as_raw_fd(),
                            libc::SOL_SOCKET,
                            libc::SO_PEERCRED,
                            std::ptr::addr_of_mut!(peer).cast(),
                            &mut len,
                        ) == 0
                            && peer.uid == libc::geteuid()
                    };
                    if same_user
                        && stream
                            .set_write_timeout(Some(Duration::from_millis(500)))
                            .is_ok()
                    {
                        let _ = write!(
                            stream,
                            "{}",
                            json!({
                                "connections": usize::from(limit) - slots.available_permits(),
                                "limit": limit, "log_ok": log_ok, "tenants": metrics.snapshot(),
                            })
                        );
                    }
                }
                log_ok = rotate(&directory).is_ok();
                std::thread::sleep(Duration::from_millis(200));
            }
        })?)
}
