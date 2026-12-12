//! `rustapex init demo && rustapex app validate demo/app.yaml` succeeds (E10-001).
#![allow(clippy::unwrap_used)]

use std::process::Command;

fn rustapex(args: &[&str], cwd: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rustapex"))
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

#[test]
fn init_then_validate() {
    let root = std::env::temp_dir().join(format!("rustapex-cli-init-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();

    let out = rustapex(&["init", "demo"], &root);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = rustapex(&["app", "validate", "demo/app.yaml"], &root);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("demo v0.1.0"));

    // Non-destructive: a second run fails and leaves the edited file alone.
    std::fs::write(root.join("demo/app.yaml"), "edited").unwrap();
    let out = rustapex(&["init", "demo"], &root);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("refusing to overwrite"));
    assert_eq!(
        std::fs::read_to_string(root.join("demo/app.yaml")).unwrap(),
        "edited"
    );

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn generate_refuses_unsafe_table_names_before_any_request() {
    let root = std::env::temp_dir();
    for args in [
        ["app", "generate", "demo", "--table", "orders;drop"],
        ["app", "generate", "demo", "--table", "Orders"],
    ] {
        let out = rustapex(&args, &root);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("lowercase letters"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = rustapex(
        &[
            "app", "generate", "demo", "--table", "orders", "--schema", "a.b",
        ],
        &root,
    );
    assert!(!out.status.success());
}
