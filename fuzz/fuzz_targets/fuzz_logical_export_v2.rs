#![no_main]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use arbitrary::Unstructured;
use fathomdb_engine::{
    decode_manifest_v2, export_logical_archive_v2, import_logical_archive_v2,
    parse_ndjson_member_bytes, parse_ustar_header_bytes, verify_ustar_archive_bytes,
    EmbedderChoice, Engine, InitialState, LogicalExportV2Options, LogicalImportV2Options,
    PreparedWrite, SourceId, LOGICAL_EXPORT_FORMAT_V2,
};
use libfuzzer_sys::fuzz_target;
use tempfile::TempDir;

const NDJSON_MEMBERS: &[&str] = &[
    "projection_registry.ndjson",
    "vector_kinds.ndjson",
    "operational_collections.ndjson",
    "canonical_nodes.ndjson",
    "canonical_edges.ndjson",
    "operational_mutations.ndjson",
    "operational_state.ndjson",
    "artifact_revisions.ndjson",
    "source_versions.ndjson",
    "source_links.ndjson",
    "source_dependencies.ndjson",
    "commit_timestamps.ndjson",
    "dependency_closures.ndjson",
    "actuation_receipts.ndjson",
    "actuation_receipt_source_refs.ndjson",
    "non_canonical_terminal_cursors.ndjson",
    "vector_rows.ndjson",
    "vector_spans.ndjson",
    "embed_probe.ndjson",
];

struct ExportV2Fixture {
    _dir: TempDir,
    template_dir: PathBuf,
    template_tar: Vec<u8>,
    work_dir: PathBuf,
    work_tar: PathBuf,
    import_target: PathBuf,
}

fn fixture() -> &'static Mutex<ExportV2Fixture> {
    static FIXTURE: OnceLock<Mutex<ExportV2Fixture>> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_logical_export_v2");
        let src_db = dir.path().join("src.sqlite");
        let engine = Engine::open_with_choice(&src_db, EmbedderChoice::None)
            .expect("open template v2 db")
            .engine;
        let src = SourceId::new("fuzz-v2").expect("valid source");
        let _ = engine.write(&[PreparedWrite::Node {
            kind: "note".to_string(),
            body: "seed node for logical-export/v2 fuzzing".to_string(),
            source_id: src,
            logical_id: Some("fuzz-n1".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }]);
        engine.close().expect("close template v2 db");

        let template_dir = dir.path().join("template_dir");
        export_logical_archive_v2(
            &src_db,
            &template_dir,
            LogicalExportV2Options { include_vectors: false, include_audit: false },
        )
        .expect("export template v2 dir");

        let template_tar_path = dir.path().join("template.tar");
        export_logical_archive_v2(
            &src_db,
            &template_tar_path,
            LogicalExportV2Options { include_vectors: false, include_audit: false },
        )
        .expect("export template v2 tar");
        let template_tar = fs::read(&template_tar_path).expect("read template v2 tar");

        let work_dir = dir.path().join("work_dir");
        let work_tar = dir.path().join("work.tar");
        let import_target = dir.path().join("import_target.sqlite");

        Mutex::new(ExportV2Fixture {
            _dir: dir,
            template_dir,
            template_tar,
            work_dir,
            work_tar,
            import_target,
        })
    })
}

fn cleanup_db_and_parts(db_path: &Path) {
    let base = db_path.as_os_str().to_string_lossy();
    for suffix in [
        "",
        "-wal",
        "-shm",
        "-journal",
        ".lock",
        ".import.part",
        ".import.part-wal",
        ".import.part-shm",
        ".import.part-journal",
    ] {
        let _ = fs::remove_file(PathBuf::from(format!("{base}{suffix}")));
    }
}

fn reset_work_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    if dst.exists() {
        fs::remove_dir_all(dst)?;
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    let raw: String = u.arbitrary().unwrap_or_default();
    raw.chars().take(max_len).collect()
}

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }

    let mut u = Unstructured::new(data);
    let mode = u.int_in_range(0..=3).unwrap_or(0);
    let payload = &data[1..];

    match mode {
        0 => {
            // Raw USTAR archive, USTAR 512-byte header, and manifest.json decoding.
            let _ = verify_ustar_archive_bytes(payload);
            if payload.len() >= 512 {
                let mut hdr = [0u8; 512];
                hdr.copy_from_slice(&payload[..512]);
                let _ = parse_ustar_header_bytes(&hdr);
            }
            let _ = decode_manifest_v2(payload);
        }
        1 => {
            // Raw NDJSON parsing across all logical-export/v2 member schemas.
            let member_idx = u.int_in_range(0..=(NDJSON_MEMBERS.len() - 1)).unwrap_or(0);
            let expected_rows = u.int_in_range(0..=8).unwrap_or(0) as u64;
            let _ = parse_ndjson_member_bytes(NDJSON_MEMBERS[member_idx], payload, expected_rows);
        }
        2 => {
            // Structured v2 directory archive with adversarial manifest or member mutations.
            let guard = fixture().lock().unwrap_or_else(|p| p.into_inner());
            cleanup_db_and_parts(&guard.import_target);
            if reset_work_dir(&guard.template_dir, &guard.work_dir).is_ok() {
                if u.arbitrary().unwrap_or(true) {
                    let manifest_path = guard.work_dir.join("manifest.json");
                    if let Ok(raw) = fs::read_to_string(&manifest_path) {
                        if let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(&raw) {
                            if u.arbitrary().unwrap_or(false) {
                                doc["format"] = serde_json::json!(arb_str(&mut u, 32));
                            } else {
                                doc["format"] = serde_json::json!(LOGICAL_EXPORT_FORMAT_V2);
                            }
                            if u.arbitrary().unwrap_or(false) {
                                doc["source_schema_version"] =
                                    serde_json::json!(u.int_in_range(0..=100).unwrap_or(40));
                            }
                            if let Some(files) = doc.get_mut("files").and_then(|v| v.as_array_mut())
                            {
                                if !files.is_empty() {
                                    let idx = u.int_in_range(0..=(files.len() - 1)).unwrap_or(0);
                                    if u.arbitrary().unwrap_or(false) {
                                        files[idx]["row_count"] =
                                            serde_json::json!(u.int_in_range(0..=100).unwrap_or(0));
                                    }
                                    if u.arbitrary().unwrap_or(false) {
                                        files[idx]["sha256"] =
                                            serde_json::json!(arb_str(&mut u, 64));
                                    }
                                }
                            }
                            let _ = fs::write(
                                &manifest_path,
                                serde_json::to_vec(&doc).unwrap_or_default(),
                            );
                        }
                    }
                } else {
                    let member_idx = u.int_in_range(0..=(NDJSON_MEMBERS.len() - 1)).unwrap_or(0);
                    let target_member = guard.work_dir.join(NDJSON_MEMBERS[member_idx]);
                    if target_member.exists() {
                        let _ = fs::write(&target_member, payload);
                    }
                }
                let _ = import_logical_archive_v2(
                    &guard.work_dir,
                    &guard.import_target,
                    LogicalImportV2Options::default(),
                );
            }
            cleanup_db_and_parts(&guard.import_target);
        }
        _ => {
            // Structured v2 tar archive with byte-level mutations fed into import_logical_archive_v2.
            let guard = fixture().lock().unwrap_or_else(|p| p.into_inner());
            cleanup_db_and_parts(&guard.import_target);
            let mut tar_bytes = if u.arbitrary().unwrap_or(true) {
                guard.template_tar.clone()
            } else {
                payload.to_vec()
            };
            if !tar_bytes.is_empty() && !payload.is_empty() {
                let offset = u.int_in_range(0..=(tar_bytes.len() - 1)).unwrap_or(0);
                let len = payload.len().min(tar_bytes.len() - offset).min(64);
                tar_bytes[offset..offset + len].copy_from_slice(&payload[..len]);
            }
            if fs::write(&guard.work_tar, &tar_bytes).is_ok() {
                let _ = import_logical_archive_v2(
                    &guard.work_tar,
                    &guard.import_target,
                    LogicalImportV2Options::default(),
                );
            }
            cleanup_db_and_parts(&guard.import_target);
        }
    }
});
