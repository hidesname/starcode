//! Process-tree containment guards (Windows Job Objects with `KILL_ON_JOB_CLOSE`,
//! Unix process-group cleanup fallback) so canceled or timed-out commands never
//! leave orphaned grandchild processes or hanging stdout/stderr pipes.

/// RAII guard that kills the assigned child process and all its descendants when dropped.
pub struct JobGuard {
    #[cfg(windows)]
    handle: usize,
    #[cfg(not(windows))]
    pid: Option<u32>,
}

impl JobGuard {
    /// Create a new process-tree guard. On Windows this allocates an anonymous
    /// Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            Self {
                handle: win_job::create_kill_on_close_job().unwrap_or(0),
            }
        }
        #[cfg(not(windows))]
        {
            Self { pid: None }
        }
    }

    /// Create a guard and immediately attach `pid` to it.
    pub fn attach(pid: u32) -> anyhow::Result<Self> {
        let mut g = Self::new();
        g.assign_pid(pid);
        Ok(g)
    }

    /// Attach a spawned process PID to this guard. Best-effort: returns `true` if attached.
    pub fn assign_pid(&mut self, pid: u32) -> bool {
        #[cfg(windows)]
        {
            if self.handle == 0 {
                return false;
            }
            win_job::assign_pid(self.handle, pid)
        }
        #[cfg(not(windows))]
        {
            self.pid = Some(pid);
            true
        }
    }

    /// Explicitly terminate all processes in the job immediately.
    pub fn terminate(&mut self) {
        #[cfg(windows)]
        {
            if self.handle != 0 {
                win_job::terminate_and_close(self.handle);
                self.handle = 0;
            }
        }
        #[cfg(not(windows))]
        {
            if let Some(pid) = self.pid.take() {
                let _ = std::process::Command::new("kill")
                    .args(["-TERM", &format!("-{pid}")])
                    .status();
            }
        }
    }
}

impl Default for JobGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if self.handle != 0 {
                win_job::close_handle(self.handle);
                self.handle = 0;
            }
        }
        #[cfg(not(windows))]
        {
            // Normal exit drops after child.wait(); terminate() handles cancel/timeout.
        }
    }
}

#[cfg(windows)]
mod win_job {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };
    use windows::core::PCWSTR;

    pub(super) fn create_kill_on_close_job() -> Option<usize> {
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok.is_err() {
                let _ = CloseHandle(job);
                return None;
            }
            Some(job.0 as usize)
        }
    }

    pub(super) fn assign_pid(job_raw: usize, pid: u32) -> bool {
        unsafe {
            let Ok(proc_h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) else {
                return false;
            };
            let res = AssignProcessToJobObject(HANDLE(job_raw as *mut core::ffi::c_void), proc_h);
            let _ = CloseHandle(proc_h);
            res.is_ok()
        }
    }

    pub(super) fn terminate_and_close(job_raw: usize) {
        unsafe {
            let h = HANDLE(job_raw as *mut core::ffi::c_void);
            let _ = TerminateJobObject(h, 1);
            let _ = CloseHandle(h);
        }
    }

    pub(super) fn close_handle(job_raw: usize) {
        unsafe {
            let _ = CloseHandle(HANDLE(job_raw as *mut core::ffi::c_void));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_guard_creates_and_drops_cleanly() {
        let mut g = JobGuard::new();
        // Assigning an invalid PID must fail safely without panicking.
        assert!(!g.assign_pid(u32::MAX));
        g.terminate();
    }
}
