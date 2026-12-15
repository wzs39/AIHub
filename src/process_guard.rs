use std::ffi::c_void;

const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
const PROCESS_SET_QUOTA: u32 = 0x0100;
const PROCESS_TERMINATE: u32 = 0x0001;

#[repr(C)]
#[derive(Default)]
struct JobObjectBasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
#[derive(Default)]
struct JobObjectExtendedLimitInformation {
    basic_limit_information: JobObjectBasicLimitInformation,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: usize, name: *const u16) -> usize;
    fn SetInformationJobObject(
        job: usize,
        info_class: i32,
        info: *const c_void,
        info_length: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: usize, process: usize) -> i32;
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> usize;
    fn CloseHandle(object: usize) -> i32;
}

/// Ensures an assigned subprocess and all its descendants terminate when this guard drops.
pub(crate) struct ProcessJobGuard(usize);

impl ProcessJobGuard {
    pub(crate) fn new() -> Option<Self> {
        let job = unsafe { CreateJobObjectW(0, std::ptr::null()) };
        if job == 0 {
            return None;
        }
        let mut info = JobObjectExtendedLimitInformation::default();
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&raw const info).cast::<c_void>(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            )
        };
        if ok == 0 {
            unsafe {
                CloseHandle(job);
            }
            return None;
        }
        Some(Self(job))
    }

    pub(crate) fn assign_pid(&self, pid: u32) -> bool {
        let proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
        if proc_handle == 0 {
            return false;
        }
        let ok = unsafe { AssignProcessToJobObject(self.0, proc_handle) };
        unsafe {
            CloseHandle(proc_handle);
        }
        ok != 0
    }
}

impl Drop for ProcessJobGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                CloseHandle(self.0);
            }
            self.0 = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::Command,
        time::{Duration, Instant},
    };

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn extended_limit_info_matches_win64_abi_size() {
        assert_eq!(std::mem::size_of::<JobObjectBasicLimitInformation>(), 64);
        assert_eq!(std::mem::size_of::<IoCounters>(), 48);
        assert_eq!(
            std::mem::size_of::<JobObjectExtendedLimitInformation>(),
            144
        );
    }

    #[test]
    fn job_guard_terminates_child_tree_on_drop() {
        let guard = ProcessJobGuard::new().expect("CreateJobObjectW + SetInformationJobObject");
        let mut child = Command::new("cmd")
            .args(["/C", "ping -n 20 127.0.0.1 >nul"])
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        assert!(guard.assign_pid(child.id()));
        drop(guard);

        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if child.try_wait().unwrap().is_some() {
                let _ = child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("child process survived ProcessJobGuard drop");
    }
}
