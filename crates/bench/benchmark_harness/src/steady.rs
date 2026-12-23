//! Makes one run comparable with the next.

/// Call first. Runs rayon on this thread alone, unless `RAYON_NUM_THREADS`
/// asks for more, and asks the system for a fast core.
pub fn steady() {
    let mut pool = rayon::ThreadPoolBuilder::new();
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        pool = pool.num_threads(1).use_current_thread();
    }
    pool.build_global().expect("nothing used rayon before");
    prefer_fast_cores();
}

/// Many processors have fast and slow cores, and a program that wanders
/// between them takes twice as long on some calls as on others.
#[cfg(windows)]
fn prefer_fast_cores() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
        HIGH_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    };
    let never_throttle = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the pointer and size describe `never_throttle`. If a call
    // fails, the run is only less steady.
    unsafe {
        let process = GetCurrentProcess();
        SetPriorityClass(process, HIGH_PRIORITY_CLASS);
        SetProcessInformation(
            process,
            ProcessPowerThrottling,
            (&never_throttle as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of_val(&never_throttle) as u32,
        );
    }
}

#[cfg(not(windows))]
fn prefer_fast_cores() {}
