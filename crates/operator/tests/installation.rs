use test_support::deploy;

#[test]
fn cluster_roles_grant_no_secret_access() {
    let roles = deploy::cluster_roles().unwrap();
    for name in ["kuberestic-controller", "kuberestic-worker"] {
        assert!(
            roles
                .iter()
                .any(|role| role.metadata.name.as_deref() == Some(name)),
            "missing {name}"
        );
    }
    for role in roles {
        for rule in role.rules.unwrap() {
            for name in rule.resources.unwrap_or_default() {
                assert!(name != "secrets" && name != "*", "{:?}", role.metadata.name);
            }
        }
    }
}
