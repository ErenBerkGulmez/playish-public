//! Windows Job nesnesi: uygulama kapandığında (çökme dahil) arka planda
//! çalışan FFmpeg kayıt sürecinin de sonlanmasını sağlar.
//!
//! Uygulamanın kendisi bu işe ATANMAZ. Atanırsa uygulamanın başlattığı her
//! süreç işe dahil olur ve uygulama kapanırken öldürülür; güncelleme kurulum
//! programı da bunlardan biridir ve güncelleme yarıda kalır.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    extern "system" {
        fn CreateJobObjectA(lp_job_attributes: *mut c_void, lp_name: *const i8) -> *mut c_void;
        fn SetInformationJobObject(
            h_job: *mut c_void,
            job_object_info_class: i32,
            lp_job_object_info: *mut c_void,
            cb_job_object_info_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: *mut c_void, h_process: *mut c_void) -> i32;
    }

    #[repr(C)]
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
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;

    /// İş tutamacı süreç boyunca açık kalır; süreç bitince kapanır ve işteki
    /// süreçler sonlandırılır.
    fn job() -> Option<*mut c_void> {
        static JOB: OnceLock<usize> = OnceLock::new();
        let handle = *JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectA(std::ptr::null_mut(), std::ptr::null());
            if job.is_null() {
                return 0;
            }
            let mut info: JobObjectExtendedLimitInformation = std::mem::zeroed();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                &mut info as *mut _ as *mut c_void,
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            );
            if ok == 0 {
                0
            } else {
                job as usize
            }
        });
        (handle != 0).then_some(handle as *mut c_void)
    }

    pub fn assign_child(process_handle: *mut c_void) -> bool {
        match job() {
            Some(job) => unsafe { AssignProcessToJobObject(job, process_handle) != 0 },
            None => false,
        }
    }
}

/// Bir alt süreci (FFmpeg), uygulama kapanınca sonlandırılacak işe ekler.
#[cfg(windows)]
/// `assign_child`'ın std::process::Child sürümü.
#[cfg(windows)]
pub fn assign_std_child(child: &std::process::Child) -> bool {
    use std::os::windows::io::AsRawHandle;
    imp::assign_child(child.as_raw_handle() as *mut std::ffi::c_void)
}

#[cfg(not(windows))]
pub fn assign_std_child(_child: &std::process::Child) -> bool {
    false
}

pub fn assign_child(child: &tokio::process::Child) -> bool {
    child
        .raw_handle()
        .map(|handle| imp::assign_child(handle as *mut std::ffi::c_void))
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn assign_child(_child: &tokio::process::Child) -> bool {
    false
}
