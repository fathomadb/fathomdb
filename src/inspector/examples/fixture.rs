#[path = "../tests/fixtures/mod.rs"]
#[cfg(target_os = "linux")]
mod fixtures;
#[cfg(target_os = "linux")]
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("fixture directory"));
    if std::env::args().nth(2).as_deref() == Some("comparison-policy") {
        println!("{}", fixtures::comparison_policy(&dir).display());
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("parity-0840") {
        println!("{}", fixtures::parity_0840(&dir).display());
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("retrieval-lifecycle-0840") {
        println!("{}", fixtures::retrieval_lifecycle_0840(&dir).display());
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("diagnostics-deep-0840") {
        println!("{}", fixtures::diagnostics_deep_0840(&dir).display());
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("transition-deleted") {
        let identity = std::env::args().nth(3).expect("logical_id");
        let opened =
            fathomdb_engine::Engine::open_with_choice(&dir, fathomdb_engine::EmbedderChoice::None)
                .unwrap();
        opened
            .engine
            .transition(&identity, fathomdb_engine::LifecycleState::Deleted, None)
            .unwrap();
        opened.engine.close().unwrap();
        println!("transitioned");
        return;
    }
    #[cfg(feature = "cached-cpu")]
    if std::env::args().nth(2).as_deref() == Some("parity-0839-vector") {
        println!("{}", fixtures::parity_0839_vector(&dir).display());
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("parity-0838-wal-warning") {
        use std::io::{BufRead, Write};
        let path = dir.join("parity-0838.sqlite");
        let opened = fathomdb_engine::Engine::open_with_choice_and_config(
            &path,
            fathomdb_engine::EmbedderChoice::None,
            fathomdb_engine::EngineConfig {
                wal_replication_mode: Some(fathomdb_engine::WalReplicationMode::ExternalLitestream),
                physical_erasure_policy: Some(
                    fathomdb_engine::PhysicalErasurePolicy::ExplicitMaintenance,
                ),
                ..fathomdb_engine::EngineConfig::default()
            },
        )
        .unwrap();
        opened.engine.write(&[fixtures::node("parity-anchor", "initial anchor row")]).unwrap();
        let pinner = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .unwrap();
        pinner.execute_batch("BEGIN DEFERRED;").unwrap();
        let _: i64 =
            pinner.query_row("SELECT count(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
        let payload = "W".repeat(3_600_000);
        for i in 0..20_u32 {
            opened
                .engine
                .write(&[fixtures::node(&format!("parity-wal-batch-{i}"), &payload)])
                .unwrap();
        }
        let wal_bytes = std::fs::metadata(format!("{}-wal", path.display())).unwrap().len();
        println!(
            "{}",
            serde_json::json!({
                "status": "ready",
                "db": path.to_string_lossy(),
                "wal_bytes": wal_bytes,
            })
        );
        std::io::stdout().flush().unwrap();
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(cmd) = line else {
                break;
            };
            match cmd.trim() {
                "COMMIT_MORE" => {
                    opened
                        .engine
                        .write(&[fixtures::node(
                            "parity-live-commit",
                            "live commit observed in browser UI",
                        )])
                        .unwrap();
                    println!("{}", serde_json::json!({"status": "committed"}));
                    std::io::stdout().flush().unwrap();
                }
                "CLOSE" => break,
                "" => continue,
                other => panic!("unexpected parity-0838-wal-warning command: {other}"),
            }
        }
        drop(pinner);
        opened.engine.close().unwrap();
        println!("{}", serde_json::json!({"status": "closed"}));
        std::io::stdout().flush().unwrap();
        return;
    }
    let path = fixtures::database(&dir);
    let opened =
        fathomdb_engine::Engine::open_with_choice(&path, fathomdb_engine::EmbedderChoice::None)
            .unwrap();
    opened.engine.write(&[fixtures::node("structured",r#"{"integer":9007199254740993123456789,"nested":{"null":null,"empty":"","html":"<img src=https://evil.invalid/x onerror=alert(1)>"},"array":[true,false]}"#)]).unwrap();
    opened.engine.close().unwrap();
    match std::env::args().nth(2).as_deref() {
        Some("catalog-caps") => fixtures::add_catalog_cap_cases(&path),
        Some("metadata") => fixtures::add_metadata(&path),
        Some("chunked") => fixtures::add_chunked(&path),
        Some("nullable") => fixtures::add_nullable(&path),
        Some("scale") => fixtures::add_scale(&path),
        Some("many-linked") => fixtures::add_many_related(&path),
        Some("lexical-native") => fixtures::add_lexical_native(&path),
        Some("lexical") => fixtures::add_lexical(&path),
        Some("comparison-envelope") => {
            fixtures::add_lexical_envelope(&path);
        }
        Some("comparison-expiry") => fixtures::add_comparison_expiry(&path),
        Some("graph-highdegree") => fixtures::add_graph_highdegree(&path),
        Some("graph-missing-prefix") => fixtures::add_graph_missing_prefix(&path),
        Some("graph-visual") => fixtures::add_graph_visual(&path),
        Some("graph-history") => fixtures::add_graph_history(&path),
        Some("properties") => fixtures::add_properties(&path),
        Some("properties-raw") => fixtures::add_properties_raw(&path),
        Some("ux-hub") => fixtures::add_ux_hub(&path),
        Some("graph") => fixtures::add_graph(&path),
        Some("linked") => fixtures::add_related(&path),
        Some("erasure") => fixtures::add_erasure_cases(&path),
        Some("scoped") => fixtures::add_scoped(&path),
        Some("parity-0839") => fixtures::add_parity_0839(&path),
        None => {}
        Some(_) => panic!("unknown fixture"),
    }

    println!("{}", path.display());
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("unsupported_platform: this Inspector build is qualified for Linux only");
    std::process::exit(1);
}
