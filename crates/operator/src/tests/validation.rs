use crate::{fixtures::example, worker::validation::validate};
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
