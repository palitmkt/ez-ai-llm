#[cfg(windows)]
use super::registration::Entry;
use super::*;

fn profile() -> Profile {
    Profile {
        model: "fixture".into(),
        variant: "Q4_K_M".into(),
        vram_gb: Some(24),
        backend: Choice::Vulkan,
        context: 4096,
        key_required: true,
    }
}

#[test]
fn login_profile_is_local_and_has_no_api_key() {
    let root = tempfile::tempdir().unwrap();
    assert!(load(root.path()).unwrap().is_none());
    save(root.path(), &profile()).unwrap();
    let read = load(root.path()).unwrap().unwrap();
    assert!(read.key_required);
    assert_eq!(read.model, "fixture");
    assert_eq!(read.variant, "Q4_K_M");
    assert_eq!(read.vram_gb, Some(24));
    assert!(read.backend == Choice::Vulkan);
    assert_eq!(read.context, 4096);
    let disk = std::fs::read_to_string(root.path().join(FILE)).unwrap();
    assert!(!disk.contains("api_key"));
    std::fs::write(root.path().join(FILE), "{}").unwrap();
    assert!(load(root.path()).is_err());
}

#[test]
fn protected_login_target_never_falls_back_to_blank_credentials() {
    let root = tempfile::tempdir().unwrap();
    assert!(profile().into_selection(root.path()).is_err());
    let mut no_key = profile();
    no_key.key_required = false;
    assert!(
        no_key
            .into_selection(root.path())
            .unwrap()
            .api_key
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn registry_entry_is_specific_to_a_portable_copy_and_quotes_only_the_app() {
    let one = Entry::new(Path::new(r"D:\測試 資料\ez-ai-llm.exe")).unwrap();
    let two = Entry::new(Path::new(r"D:\another\ez-ai-llm.exe")).unwrap();
    assert_ne!(one.name, two.name);
    assert_eq!(one.command, r#""D:\測試 資料\ez-ai-llm.exe" --login-start"#);
    assert!(Entry::new(Path::new(r#"D:\invalid"program.exe"#)).is_err());
    assert!(Entry::new(Path::new("relative.exe")).is_err());
}
