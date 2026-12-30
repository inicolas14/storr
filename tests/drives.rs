use storr::drives::drives;

#[cfg(windows)]
#[test]
fn lists_the_system_drive() {
    let drives = drives();

    let system = drives.iter().find(|d| d.root.as_os_str() == "C:\\");
    let system = system.expect("C: is missing");
    assert!(system.name.starts_with("C:"), "{}", system.name);
    assert!(0 < system.used && system.used <= system.total);
}

#[test]
fn lists_a_drive() {
    let drives = drives();

    assert!(!drives.is_empty());
    assert!(drives.is_sorted_by_key(|d| &d.root));
    for drive in drives {
        assert!(0 < drive.used && drive.used <= drive.total, "{drive:?}");
    }
}
