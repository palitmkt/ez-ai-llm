use super::*;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

fn fixture(files: &[(&str, &[u8])]) -> (Archive, Vec<u8>) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, bytes) in files {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let digest = Box::leak(format!("{:x}", Sha256::digest(&bytes)).into_boxed_str());
    (
        Archive::new("b13070", "test.zip", bytes.len() as u64, digest),
        bytes,
    )
}

#[test]
fn installs_verified_bundle_and_keeps_a_previous_build() {
    let home = tempfile::tempdir().unwrap();
    let manager = EngineManager::new(home.path()).unwrap();
    let (archive, bytes) = fixture(&[("llama-server.exe", b"server"), ("ggml.dll", b"dll")]);
    for build in [Build::B13069, Build::B13070] {
        let engine = manager
            .assemble(build, Backend::Cpu, &[archive], |_| Ok(Cursor::new(&bytes)))
            .unwrap();
        assert_eq!(
            fs::read(engine.directory.join("llama-server.exe")).unwrap(),
            b"server"
        );
        let cached = manager
            .assemble(
                build,
                Backend::Cpu,
                &[archive],
                |_| -> Result<Cursor<&[u8]>, _> { panic!("reopen must work offline") },
            )
            .unwrap();
        assert_eq!(cached.directory, engine.directory);
    }
    assert!(
        manager
            .installed(Build::B13069, Backend::Cpu)
            .unwrap()
            .is_some()
    );
}

#[test]
fn does_not_publish_an_invalid_install() {
    let home = tempfile::tempdir().unwrap();
    let manager = EngineManager::new(home.path()).unwrap();
    let (archive, mut bytes) = fixture(&[("llama-server.exe", b"server")]);
    bytes[0] ^= 1;
    assert!(matches!(
        manager.assemble(Build::B13070, Backend::Cpu, &[archive], |_| Ok(
            Cursor::new(&bytes)
        )),
        Err(EngineError::UnverifiedArchive(_))
    ));
    assert!(
        manager
            .installed(Build::B13070, Backend::Cpu)
            .unwrap()
            .is_none()
    );
}

#[test]
fn rejects_non_flat_names_and_cross_archive_collisions() {
    let home = tempfile::tempdir().unwrap();
    let manager = EngineManager::new(home.path()).unwrap();
    let (bad, bad_bytes) = fixture(&[("extra/ggml.dll", b"not flat")]);
    assert!(matches!(
        manager.assemble(Build::B13070, Backend::Cpu, &[bad], |_| Ok(Cursor::new(
            &bad_bytes
        ))),
        Err(EngineError::InvalidBundle(_))
    ));
    let (archive, bytes) = fixture(&[("llama-server.exe", b"server")]);
    assert!(matches!(
        manager.assemble(Build::B13070, Backend::Cuda, &[archive, archive], |_| Ok(
            Cursor::new(&bytes)
        )),
        Err(EngineError::InvalidBundle(_))
    ));
}
