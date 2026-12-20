use std::path::PathBuf;
use std::sync::OnceLock;

pub fn synthetic_catalog() -> PathBuf {
    static INDEX: OnceLock<PathBuf> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let index = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../firmware/packages/index.toml");
            let uf2 = linkboy::encode_application(&[3; 2048], 0x26000, linkboy::NRF52840_FAMILY_ID)
                .expect("synthetic UF2");
            let payloads = [
                ("retinue.heltec-v4", vec![0x5a; 8192], Some(4096)),
                ("retinue.t114", uf2, None),
            ]
            .into_iter()
            .map(|(id, bytes, write_bytes)| {
                (
                    id.to_string(),
                    linkboy::StagedPayload { bytes, write_bytes },
                )
            })
            .collect();
            let stage = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join(concat!("synthetic-catalog-", env!("CARGO_CRATE_NAME")));
            let _ = std::fs::remove_dir_all(&stage);
            let packages = stage.join("firmware/packages");
            linkboy::stage_catalog(&index, &packages, &"ab".repeat(20), payloads)
                .expect("stage verifies");
            packages.join("index.toml")
        })
        .clone()
}
