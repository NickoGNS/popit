use std::collections::BTreeSet;

const ONLY_DENY_ALLOWS: &str = "Apache-2.0 WITH LLVM-exception";

fn names(list: Option<&toml::Value>) -> BTreeSet<String> {
    list.and_then(toml::Value::as_array)
        .expect("a list of licence names")
        .iter()
        .map(|name| name.as_str().expect("a licence name").to_string())
        .collect()
}

#[test]
fn deny_and_about_accept_the_same_licences() {
    let deny: toml::Value = toml::from_str(include_str!("../deny.toml")).unwrap();
    let about: toml::Value = toml::from_str(include_str!("../about.toml")).unwrap();
    let mut allowed = names(deny.get("licenses").and_then(|l| l.get("allow")));
    allowed.remove(ONLY_DENY_ALLOWS);
    let accepted = names(about.get("accepted"));
    let only_deny: Vec<_> = allowed.difference(&accepted).collect();
    let only_about: Vec<_> = accepted.difference(&allowed).collect();
    assert!(
        only_deny.is_empty() && only_about.is_empty(),
        "licence lists differ: only in deny.toml {only_deny:?}, only in about.toml {only_about:?}"
    );
}
