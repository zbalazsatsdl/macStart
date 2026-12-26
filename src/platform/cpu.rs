//! How much processor time every process has used so far.

use std::ffi::c_void;
use std::sync::LazyLock;
use std::time::Duration;

use super::private_symbol;
use crate::model::Pid;

/// One process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub pid: Pid,
    pub parent: Pid,
    /// The app that macOS holds responsible for it. Services that work for an app
    /// are not its children.
    pub responsible: Option<Pid>,
    pub time: Duration,
}

type ResponsibleFn = unsafe extern "C" fn(Pid) -> Pid;

/// All processes of this user. Others do not tell.
pub fn usage() -> Vec<Usage> {
    // SAFETY: private but long-standing. Takes a process and returns another.
    static RESPONSIBLE: LazyLock<Option<ResponsibleFn>> = LazyLock::new(|| unsafe {
        private_symbol(None, c"responsibility_get_pid_responsible_for_pid")
    });
    // SAFETY: with no buffer it returns how many there are.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    // Some more may start in the meantime.
    let mut pids: Vec<Pid> = vec![0; count.max(0) as usize + 32];
    let size = size_of_val(pids.as_slice()) as i32;
    // SAFETY: the buffer has that size.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), size) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter()
        .filter(|pid| *pid > 0)
        .filter_map(|pid| {
            // SAFETY: plain numbers, for which zero is fine.
            let mut info: libc::proc_taskallinfo = unsafe { std::mem::zeroed() };
            let size = size_of_val(&info) as i32;
            let buffer = std::ptr::from_mut(&mut info).cast::<c_void>();
            // SAFETY: the buffer has the type and size that go with the request.
            let got =
                unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, buffer, size) };
            (got == size).then(|| Usage {
                pid,
                parent: info.pbsd.pbi_ppid as Pid,
                // SAFETY: as above.
                responsible: RESPONSIBLE.map(|f| unsafe { f(pid) }).filter(|p| *p > 0),
                time: ticks(info.ptinfo.pti_total_user + info.ptinfo.pti_total_system),
            })
        })
        .collect()
}

/// Converts from the unit of the processor's clock.
fn ticks(n: u64) -> Duration {
    static UNIT: LazyLock<(u64, u64)> = LazyLock::new(|| {
        #[repr(C)]
        struct Timebase {
            numer: u32,
            denom: u32,
        }
        unsafe extern "C" {
            fn mach_timebase_info(info: *mut Timebase) -> i32;
        }
        let mut info = Timebase { numer: 1, denom: 1 };
        // SAFETY: fills in the two numbers.
        unsafe { mach_timebase_info(&mut info) };
        (info.numer.max(1).into(), info.denom.max(1).into())
    });
    Duration::from_nanos((u128::from(n) * u128::from(UNIT.0) / u128::from(UNIT.1)) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn work_shows_up_in_seconds() {
        let me = std::process::id() as Pid;
        let time = || usage().iter().find(|u| u.pid == me).expect("it is running").time;
        let (before, start) = (time(), Instant::now());
        while start.elapsed() < Duration::from_millis(300) {
            std::hint::black_box(0);
        }
        // Other tests run in this process, too, so there is no upper limit.
        assert!(time() - before >= Duration::from_millis(150));
    }
}
