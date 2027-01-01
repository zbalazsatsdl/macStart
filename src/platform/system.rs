//! How much memory and processor time the whole Mac uses. Everything here is a quick
//! question to the kernel, which wakes no other process.

use std::ffi::c_void;
use std::sync::LazyLock;

/// Of something that there is only so much of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub used: u64,
    pub total: u64,
}

/// What the kernel says right now. A part is missing if it did not answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    /// In bytes, counted like "Memory Used" in Activity Monitor.
    pub memory: Option<Share>,
    /// In bytes. macOS makes more swap space as it needs it.
    pub swap: Option<Share>,
    /// The memory of MacStart in bytes, as Activity Monitor shows it.
    pub own: Option<u64>,
    pub ticks: Option<Ticks>,
}

/// How long the cores have been busy and idle since the Mac started, all of them
/// together. The kernel counts in a unit of its own, and starts again at 0 when the
/// numbers get too large.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ticks {
    pub busy: u32,
    pub idle: u32,
}

pub fn read() -> Reading {
    Reading { memory: memory(), swap: swap(), own: own(), ticks: ticks() }
}

type HostStatistics = unsafe extern "C" fn(u32, i32, *mut i32, *mut u32) -> i32;

/// Asks the kernel about the whole Mac. `T` has to be the plain struct of numbers that
/// goes with the request and the function.
fn ask<T>(function: HostStatistics, request: i32) -> Option<T> {
    /// Every call counts as another user of the port, so one has to be enough.
    static HOST: LazyLock<u32> = LazyLock::new(|| {
        unsafe extern "C" {
            fn mach_host_self() -> u32;
        }
        // SAFETY: no preconditions.
        unsafe { mach_host_self() }
    });
    // SAFETY: plain numbers, for which zero is fine.
    let mut info: T = unsafe { std::mem::zeroed() };
    let mut count = (size_of::<T>() / size_of::<i32>()) as u32;
    let buffer = std::ptr::from_mut(&mut info).cast::<i32>();
    // SAFETY: the kernel writes at most `count` numbers, which is the size of the buffer.
    let error = unsafe { function(*HOST, request, buffer, &mut count) };
    (error == 0).then_some(info)
}

/// The same for a value of the system that has a name.
fn value<T>(name: [i32; 2]) -> Option<T> {
    // SAFETY: plain numbers, for which zero is fine.
    let mut value: T = unsafe { std::mem::zeroed() };
    let mut size = size_of::<T>();
    let (mut name, buffer) = (name, std::ptr::from_mut(&mut value).cast::<c_void>());
    // SAFETY: both buffers have the size that goes with them, and nothing is set.
    let error =
        unsafe { libc::sysctl(name.as_mut_ptr(), 2, buffer, &mut size, std::ptr::null_mut(), 0) };
    (error == 0 && size == size_of::<T>()).then_some(value)
}

fn memory() -> Option<Share> {
    static TOTAL: LazyLock<Option<u64>> = LazyLock::new(|| value([libc::CTL_HW, libc::HW_MEMSIZE]));
    let info: libc::vm_statistics64 = ask(libc::host_statistics64, libc::HOST_VM_INFO64)?;
    // Files that are only kept in case somebody needs them again do not count, and
    // neither does what apps offered to give back.
    let apps = u64::from(info.internal_page_count.saturating_sub(info.purgeable_count));
    let pages = apps + u64::from(info.wire_count) + u64::from(info.compressor_page_count);
    // SAFETY: a constant that is set before the process starts.
    let page = unsafe { libc::vm_page_size } as u64;
    Some(Share { used: pages * page, total: (*TOTAL)? })
}

fn swap() -> Option<Share> {
    let swap: libc::xsw_usage = value([libc::CTL_VM, libc::VM_SWAPUSAGE])?;
    Some(Share { used: swap.xsu_used, total: swap.xsu_total })
}

fn own() -> Option<u64> {
    // SAFETY: plain numbers, for which zero is fine.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let buffer = std::ptr::from_mut(&mut info).cast::<libc::rusage_info_t>();
    let me = std::process::id() as i32;
    // SAFETY: the buffer has the type that goes with the request.
    let error = unsafe { libc::proc_pid_rusage(me, libc::RUSAGE_INFO_V4, buffer) };
    (error == 0).then_some(info.ri_phys_footprint)
}

fn ticks() -> Option<Ticks> {
    let info: libc::host_cpu_load_info = ask(libc::host_statistics, libc::HOST_CPU_LOAD_INFO)?;
    let of = |state: i32| info.cpu_ticks[state as usize];
    let busy = [libc::CPU_STATE_USER, libc::CPU_STATE_SYSTEM, libc::CPU_STATE_NICE];
    let busy = busy.into_iter().map(of).fold(0, u32::wrapping_add);
    Some(Ticks { busy, idle: of(libc::CPU_STATE_IDLE) })
}

/// Copy the mount table into our own buffer so other threads can read it too.
pub fn disks() -> Vec<(String, u64, u64)> {
    // SAFETY: A null buffer asks for the number of mounts.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count <= 0 {
        return vec![];
    }
    let mut mounts = Vec::<libc::statfs>::with_capacity(count as usize + 8);
    let bytes = mounts.capacity() * std::mem::size_of::<libc::statfs>();
    // SAFETY: The buffer has room for bytes and only returned entries are read.
    let read = unsafe { libc::getfsstat(mounts.as_mut_ptr(), bytes as i32, libc::MNT_NOWAIT) };
    if read <= 0 {
        return vec![];
    }
    // SAFETY: getfsstat initialized these entries.
    unsafe { mounts.set_len((read as usize).min(mounts.capacity())) };
    let mut disks = Vec::new();
    for mount in mounts {
        if mount.f_flags as i32 & libc::MNT_LOCAL == 0 {
            continue;
        }
        let path = mount.f_mntonname.map(|c| c as u8);
        let Ok(path) = std::ffi::CStr::from_bytes_until_nul(&path) else { continue };
        let name = path.to_string_lossy();
        let label = match name.as_ref() {
            "/Volumes/Recovery" if mount.f_flags as i32 & libc::MNT_DONTBROWSE != 0 => continue,
            "/" => "Mac",
            _ => match name.strip_prefix("/Volumes/") {
                Some(volume) if !volume.contains('/') => volume,
                _ => continue,
            },
        };
        let mut info = mount;
        // SAFETY: The mount path is terminated and info is writable.
        if unsafe { libc::statfs(path.as_ptr(), &mut info) } == 0 && info.f_blocks > 0 {
            let block = u64::from(info.f_bsize);
            disks.push((
                label.to_owned(),
                info.f_bavail.saturating_mul(block),
                info.f_blocks.saturating_mul(block),
            ));
        }
    }
    disks
}

pub fn uptime() -> Option<u64> {
    let boot: libc::timeval = value([libc::CTL_KERN, libc::KERN_BOOTTIME])?;
    let elapsed = std::time::SystemTime::UNIX_EPOCH.elapsed().ok()?;
    elapsed.as_secs().checked_sub(boot.tv_sec.try_into().ok()?)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_answers_with_sane_numbers() {
        let now = read();
        let memory = now.memory.unwrap();
        assert!(memory.used > 0 && memory.used < memory.total);
        let swap = now.swap.unwrap();
        assert!(swap.used <= swap.total);
        assert!(now.own.unwrap() > 0 && now.own.unwrap() < memory.used);
        assert!(now.ticks.unwrap().idle > 0);
    }
}
