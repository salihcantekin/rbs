//! macOS: `task_threads` on this task, then `thread_info(THREAD_EXTENDED_INFO)` for
//! each thread's `pth_name`.

use libc::{
    THREAD_EXTENDED_INFO, THREAD_EXTENDED_INFO_COUNT, mach_msg_type_number_t, mach_port_t,
    thread_act_array_t, thread_extended_info,
};

// Not in `libc` (or deprecated there, which points to `mach2`): <mach/mach_port.h> and
// <mach/mach_init.h>, both part of libSystem.
unsafe extern "C" {
    fn mach_port_deallocate(task: mach_port_t, name: mach_port_t) -> libc::kern_return_t;
    static mach_task_self_: mach_port_t;
}

pub(super) fn names() -> Option<Vec<String>> {
    let mut list: thread_act_array_t = std::ptr::null_mut();
    let mut count: mach_msg_type_number_t = 0;
    // SAFETY: `task_threads` on our own task port (`mach_task_self` reads a process
    // global) writes a vm-allocated array of `count` thread ports into `list`. Each
    // port is read once, queried, and its send right released; the array is freed with
    // `vm_deallocate` of exactly its size. `thread_info` writes at most `info_count`
    // integers into a correctly sized, zeroed `thread_extended_info`.
    unsafe {
        let task = mach_task_self_;
        if libc::task_threads(task, &mut list, &mut count) != libc::KERN_SUCCESS || list.is_null() {
            return None;
        }
        let threads = std::slice::from_raw_parts(list, count as usize);
        let mut names = Vec::with_capacity(threads.len());
        for &thread in threads {
            let mut info: thread_extended_info = std::mem::zeroed();
            let mut info_count = THREAD_EXTENDED_INFO_COUNT;
            let ok = libc::thread_info(
                thread,
                THREAD_EXTENDED_INFO as libc::thread_flavor_t,
                (&mut info as *mut thread_extended_info).cast(),
                &mut info_count,
            ) == libc::KERN_SUCCESS;
            let name = if ok {
                let bytes: Vec<u8> = info.pth_name.iter().map(|c| *c as u8).collect();
                super::name_of(&bytes)
            } else {
                "?".to_owned()
            };
            names.push(name);
            mach_port_deallocate(task, thread);
        }
        libc::vm_deallocate(
            task,
            list as libc::vm_address_t,
            count as usize * std::mem::size_of::<mach_port_t>(),
        );
        Some(names)
    }
}
