use crate::{
    fixtures::{example, settings},
    source::validation::source_size,
};

#[test]
fn reject_empty_source_and_count_nested_files() {
    let dir = tempfile::tempdir().unwrap();
    assert!(source_size(dir.path()).is_err());
    std::fs::create_dir(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("nested/file"), b"abc").unwrap();
    assert_eq!(source_size(dir.path()).unwrap(), 3);
}

#[test]
fn reject_invalid_hooks_at_admission() {
    let cfg = settings();
    let mut plan = example("advanced/validation");
    cfg.check(&plan).unwrap();
    let hook = plan.spec.hooks.pre_backup.as_mut().unwrap();
    hook.timeout = Some("0s".into());
    assert!(cfg.check(&plan).is_err());
    let hook = plan.spec.hooks.pre_backup.as_mut().unwrap();
    hook.timeout = None;
    hook.command.clear();
    assert!(cfg.check(&plan).is_err());
    let hook = plan.spec.hooks.pre_backup.as_mut().unwrap();
    hook.command.push("true".into());
    hook.image = "bad image".into();
    assert!(cfg.check(&plan).is_err());
}
