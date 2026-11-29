use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub struct Identity {
    pid: i32,
    started_s: u64,
    started_us: u64,
}

#[derive(Serialize)]
pub struct Process {
    identity: Identity,
    name: String,
}

#[cfg(target_os = "macos")]
fn inspect(pid: i32) -> Option<Process> {
    use std::{
        ffi::{CStr, OsStr},
        mem::{MaybeUninit, size_of},
        os::unix::ffi::OsStrExt,
        path::Path,
    };

    if pid <= 1 || pid as u32 == std::process::id() {
        return None;
    }
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // libproc writes the structure on success and reports the number of bytes written.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    if info.pbi_uid != unsafe { libc::geteuid() } || info.pbi_status == libc::SZOMB {
        return None;
    }
    let mut path = [0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let bytes = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    let name = (bytes > 0)
        .then(|| {
            CStr::from_bytes_until_nul(&path)
                .ok()
                .and_then(|path| Path::new(OsStr::from_bytes(path.to_bytes())).file_name())
                .map(|name| name.to_string_lossy().into_owned())
        })
        .flatten()
        .unwrap_or_else(|| {
            let name: Vec<u8> = info
                .pbi_name
                .iter()
                .map(|&ch| ch as u8)
                .take_while(|&ch| ch != 0)
                .collect();
            String::from_utf8_lossy(&name).into_owned()
        });
    Some(Process {
        name,
        identity: Identity {
            pid,
            started_s: info.pbi_start_tvsec,
            started_us: info.pbi_start_tvusec,
        },
    })
}

#[cfg(target_os = "macos")]
fn list(query: &str) -> Result<Vec<Process>> {
    let query = query.trim().to_lowercase();
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    ensure!(count >= 0, "Could not read running processes");
    let mut pids = vec![0_i32; count as usize + 64];
    let size = std::mem::size_of_val(pids.as_slice()) as i32;
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    ensure!(count >= 0, "Could not read running processes");
    pids.truncate(count as usize);
    let mut matches: Vec<_> = pids
        .into_iter()
        .filter_map(inspect)
        .filter_map(|process| match_score(&process, &query).map(|score| (score, process)))
        .collect();
    matches.sort_by(|(a, first), (b, second)| {
        (a, first.name.to_lowercase(), first.identity.pid).cmp(&(
            b,
            second.name.to_lowercase(),
            second.identity.pid,
        ))
    });
    Ok(matches
        .into_iter()
        .take(50)
        .map(|(_, process)| process)
        .collect())
}

fn match_score(process: &Process, query: &str) -> Option<u8> {
    let pid = process.identity.pid.to_string();
    let name = process.name.to_lowercase();
    if pid == query || name == query {
        Some(0)
    } else if name.starts_with(query) || (!query.is_empty() && pid.starts_with(query)) {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
fn list(_query: &str) -> Result<Vec<Process>> {
    anyhow::bail!("Process search requires macOS")
}

#[cfg(target_os = "macos")]
fn kill(identity: Identity) -> Result<()> {
    let live =
        inspect(identity.pid).context("That process has already exited or is unavailable")?;
    ensure!(
        live.identity == identity,
        "The PID now belongs to a different process"
    );
    if unsafe { libc::kill(identity.pid, libc::SIGKILL) } != 0 {
        return Err(std::io::Error::last_os_error()).context("Could not kill the process");
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn kill(_identity: Identity) -> Result<()> {
    anyhow::bail!("Process termination requires macOS")
}

#[tauri::command]
pub async fn search_processes(query: String) -> Result<Vec<Process>, String> {
    if query.chars().count() > 160 {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(move || list(&query))
        .await
        .map_err(|error| error.to_string())?
        .map_err(crate::settings::message)
}

#[tauri::command]
pub fn kill_process(identity: Identity) -> Result<(), String> {
    kill(identity).map_err(crate::settings::message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn finds_child_by_name_and_pid_and_rejects_a_stale_identity() -> Result<()> {
        let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn()?;
        let outcome = (|| -> Result<()> {
            let pid = child.id() as i32;
            let process = inspect(pid).context("could not inspect test child")?;
            assert_eq!(match_score(&process, "sleep"), Some(0));
            assert_eq!(list(&pid.to_string())?[0].identity.pid, pid);
            let mut stale = process.identity;
            stale.started_s -= 1;
            assert!(kill(stale).is_err());
            kill(process.identity)?;
            Ok(())
        })();
        if outcome.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        outcome?;
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        Ok(())
    }
}
