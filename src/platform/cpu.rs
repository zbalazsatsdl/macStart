//! How much processor time every process has used so far.

use std::collections::HashMap;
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

/// Reads the times of all processes of this user again and again. There are
/// hundreds, so it remembers what does not change.
#[derive(Default)]
pub struct Meter {
    /// The parent of each process and who is responsible for it, or `None` if it
    /// belongs to another user. Those do not tell.
    known: HashMap<Pid, Option<(Pid, Option<Pid>)>>,
    reads: u32,
}

impl Meter {
    pub fn read(&mut self) -> Vec<Usage> {
        /// Numbers of processes are used again at some point.
        const FORGET: u32 = 30;
        if self.reads.is_multiple_of(FORGET) {
            self.known.clear();
        }
        self.reads += 1;
        let pids = processes();
        let before = std::mem::take(&mut self.known);
        let mut usage = vec![];
        for pid in pids {
            let relatives = match before.get(&pid) {
                Some(known) => *known,
                None => relatives(pid),
            };
            self.known.insert(pid, relatives);
            if let Some((parent, responsible)) = relatives
                && let Some(info) = ask::<libc::proc_taskinfo>(pid, libc::PROC_PIDTASKINFO)
            {
                let time = ticks(info.pti_total_user + info.pti_total_system);
                usage.push(Usage { pid, parent, responsible, time });
            }
        }
        usage
    }
}

/// The numbers of all processes.
fn processes() -> Vec<Pid> {
    // SAFETY: with no buffer it returns how many there are.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    // Some more may start in the meantime.
    let mut pids: Vec<Pid> = vec![0; count.max(0) as usize + 32];
    let size = size_of_val(pids.as_slice()) as i32;
    // SAFETY: the buffer has that size.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), size) };
    pids.truncate(count.max(0) as usize);
    pids.retain(|pid| *pid > 0);
    pids
}

/// Asks the kernel about a process of this user. `T` has to be the plain struct
/// of numbers that goes with the request.
fn ask<T>(pid: Pid, request: i32) -> Option<T> {
    // SAFETY: plain numbers, for which zero is fine.
    let mut info: T = unsafe { std::mem::zeroed() };
    let size = size_of_val(&info) as i32;
    let buffer = std::ptr::from_mut(&mut info).cast::<c_void>();
    // SAFETY: the buffer has the type and size that go with the request.
    let got = unsafe { libc::proc_pidinfo(pid, request, 0, buffer, size) };
    (got == size).then_some(info)
}

/// The parent of a process, and who is responsible for it.
fn relatives(pid: Pid) -> Option<(Pid, Option<Pid>)> {
    // SAFETY: private but long-standing. Takes a process and returns another.
    static RESPONSIBLE: LazyLock<Option<ResponsibleFn>> = LazyLock::new(|| unsafe {
        private_symbol(None, c"responsibility_get_pid_responsible_for_pid")
    });
    let info = ask::<libc::proc_taskallinfo>(pid, libc::PROC_PIDTASKALLINFO)?;
    // SAFETY: as above.
    let responsible = RESPONSIBLE.map(|f| unsafe { f(pid) }).filter(|p| *p > 0);
    Some((info.pbsd.pbi_ppid as Pid, responsible))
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
        let mut meter = Meter::default();
        let mut time = || meter.read().iter().find(|u| u.pid == me).expect("it is running").time;
        let (before, start) = (time(), Instant::now());
        while start.elapsed() < Duration::from_millis(300) {
            std::hint::black_box(0);
        }
        // Other tests run in this process, too, so there is no upper limit.
        assert!(time() - before >= Duration::from_millis(150));
    }
}
