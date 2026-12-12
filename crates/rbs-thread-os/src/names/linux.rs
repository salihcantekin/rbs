//! Linux: `/proc/self/task/<tid>/comm` (the kernel keeps 15 bytes of each name).

pub(super) fn names() -> Option<Vec<String>> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    let names = tasks
        .filter_map(Result::ok)
        .filter_map(|task| std::fs::read(task.path().join("comm")).ok())
        .map(|comm| super::name_of(&comm))
        .collect();
    Some(names)
}
