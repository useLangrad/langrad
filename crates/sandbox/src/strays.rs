//! Finds programs that left their process group but still run in the sandbox
//! of one job, and ends them.

use std::path::Path;

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{CStr, c_char, c_int, c_void};

    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut c_void, bytes: c_int) -> c_int;
        /// 0 if the program may do it, or has no sandbox at all
        fn sandbox_check(id: c_int, action: *const c_char, kind: c_int, ...) -> c_int;
        fn kill(id: c_int, signal: c_int) -> c_int;
    }

    const PATH: c_int = 1;
    const DO_NOT_LOG: c_int = 0x4000_0000;
    const SIGKILL: c_int = 9;

    pub fn all() -> Vec<c_int> {
        let mut ids: Vec<c_int> = vec![0; 100_000];
        // SAFETY: the size given is the size of the buffer in bytes.
        let n = unsafe { proc_listallpids(ids.as_mut_ptr().cast(), (ids.len() * 4) as c_int) };
        ids.truncate(n.max(0) as usize);
        ids
    }

    pub fn has_sandbox(id: c_int) -> bool {
        // SAFETY: without an action no further argument is read.
        unsafe { sandbox_check(id, std::ptr::null(), 0) == 1 }
    }

    pub fn may_write(id: c_int, path: &CStr) -> bool {
        let action = c"file-write-data".as_ptr();
        // SAFETY: both texts end with a zero and outlive the call.
        unsafe { sandbox_check(id, action, PATH | DO_NOT_LOG, path.as_ptr()) == 0 }
    }

    pub fn end(id: c_int) {
        // SAFETY: takes two numbers; `id` is above 1, so it is one program.
        unsafe { kill(id, SIGKILL) };
    }
}

/// End every program whose sandbox lets it write to `work` but not to the
/// folder around it. Only programs started for this job have such a sandbox.
#[cfg(target_os = "macos")]
pub fn kill(work: &Path) {
    let text = |p: &Path| std::ffi::CString::new(p.to_str()?).ok();
    let Some((inside, around)) = text(work).zip(work.parent().and_then(text)) else {
        return;
    };
    // Again until none is left, as one may start another meanwhile.
    for _ in 0..100 {
        let mut found = false;
        for id in system::all().into_iter().filter(|id| *id > 1) {
            if system::has_sandbox(id)
                && system::may_write(id, &inside)
                && !system::may_write(id, &around)
            {
                system::end(id);
                found = true;
            }
        }
        if !found {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn kill(_: &Path) {}
