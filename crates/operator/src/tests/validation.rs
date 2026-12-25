use crate::{fixtures::example, source::validation::validate};
use std::fs;
use tempfile::tempdir;

fn static_site() -> tempfile::TempDir {
    let root = tempdir().unwrap();
    fs::write(root.path().join("index.html"), "home").unwrap();
    fs::create_dir(root.path().join("images")).unwrap();
    fs::create_dir_all(root.path().join("blog/assets")).unwrap();
    fs::write(root.path().join("blog/index.html"), "blog").unwrap();
    root
}

#[test]
fn validation_requires_assets_beside_each_site_index() {
    let root = static_site();
    let rules = example("advanced/validation").spec.validation;
    fs::write(root.path().join("images/logo.png"), "logo").unwrap();
    fs::create_dir(root.path().join("shop")).unwrap();
    fs::write(root.path().join("shop/index.html"), "shop").unwrap();
    assert!(validate(root.path(), &rules).is_err());
    fs::create_dir(root.path().join("shop/assets")).unwrap();
    assert_eq!(validate(root.path(), &rules).unwrap(), 16);
    fs::write(root.path().join("shop/index.html"), "").unwrap();
    assert!(validate(root.path(), &rules).is_err());
}

#[test]
fn validation_accepts_either_image_format_regardless_of_case() {
    let root = static_site();
    let rules = example("advanced/validation").spec.validation;
    assert!(validate(root.path(), &rules).is_err());
    fs::write(root.path().join("images/logo.JPG"), "image").unwrap();
    validate(root.path(), &rules).unwrap();
}

#[test]
fn invalid_rules_fail_without_scanning_a_volume() {
    let cfg = crate::fixtures::settings();
    for invalid in ["", "/etc/passwd", "a//b", "../data", "bad["] {
        let mut p = example("advanced/validation");
        p.spec.validation.any_files = vec![invalid.into()];
        assert!(cfg.check(&p).is_err(), "{invalid}");
    }
    let mut p = example("advanced/validation");
    p.spec.validation.collections[0].sibling_directories = vec!["nested/assets".into()];
    assert!(cfg.check(&p).is_err());
}
