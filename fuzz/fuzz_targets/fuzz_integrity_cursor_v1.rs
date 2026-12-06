#![no_main]

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use arbitrary::Unstructured;
use fathomdb_engine::{
    decode_integrity_cursor_v1_for_fuzz, forge_integrity_cursor_v1_for_fuzz,
    forge_raw_integrity_cursor_v1_for_fuzz, inspect_data_plane_integrity,
    DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1, EmbedderChoice, Engine, InitialState,
    PreparedWrite, SourceId,
};
use libfuzzer_sys::fuzz_target;
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;

const ALL_CHECKS: [DataPlaneIntegrityCheckV1; 5] = [
    DataPlaneIntegrityCheckV1::DependencyChain,
    DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
    DataPlaneIntegrityCheckV1::ProjectionGeneration,
    DataPlaneIntegrityCheckV1::MutationReadiness,
    DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
];

struct CursorFixture {
    _dir: TempDir,
    db_path: PathBuf,
    conn: Connection,
}

fn fixture() -> &'static Mutex<CursorFixture> {
    static FIXTURE: OnceLock<Mutex<CursorFixture>> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_integrity_cursor_v1");
        let db_path = dir.path().join("cursor_fuzz.sqlite");
        let engine = Engine::open_with_choice(&db_path, EmbedderChoice::None)
            .expect("open cursor fuzz db")
            .engine;
        let src = SourceId::new("cursor-fuzz").expect("valid source");
        let _ = engine.write(&[
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "cursor fuzz node 1".to_string(),
                source_id: src.clone(),
                logical_id: Some("cf-1".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "cursor fuzz node 2".to_string(),
                source_id: src.clone(),
                logical_id: Some("cf-2".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                from: "cf-1".to_string(),
                to: "cf-2".to_string(),
                kind: "rel".to_string(),
                body: Some("cursor fuzz edge".to_string()),
                source_id: src,
                logical_id: Some("cf-e1".to_string()),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ]);
        engine.close().expect("close cursor fuzz db");

        let conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .expect("open read-only cursor fuzz connection");

        Mutex::new(CursorFixture { _dir: dir, db_path, conn })
    })
}

fn arb_checks(u: &mut Unstructured<'_>) -> Vec<DataPlaneIntegrityCheckV1> {
    let mask = u.int_in_range(1..=31).unwrap_or(1);
    let mut out = Vec::new();
    for (idx, check) in ALL_CHECKS.iter().copied().enumerate() {
        if (mask & (1 << idx)) != 0 {
            out.push(check);
        }
    }
    if out.is_empty() {
        out.push(DataPlaneIntegrityCheckV1::DependencyChain);
    }
    out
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
    let mode = u.int_in_range(0..=2).unwrap_or(0);
    let payload = &data[1..];
    let guard = fixture().lock().unwrap_or_else(|p| p.into_inner());
    let checks = arb_checks(&mut u);

    match mode {
        0 => {
            // Raw token fuzzing against both direct decode and inspect_data_plane_integrity.
            let token = String::from_utf8_lossy(payload).into_owned();
            let _ = decode_integrity_cursor_v1_for_fuzz(&guard.conn, &token, &checks);
            if let Ok(mut req) = DataPlaneIntegrityRequestV1::new(checks, 10, 5) {
                req.resume_cursor = Some(token);
                let _ = inspect_data_plane_integrity(&guard.db_path, req);
            }
        }
        1 => {
            // MAC-valid structured `fdbdpi1` cursor with arbitrary CursorPosition & eff.
            let ci = u.int_in_range(0..=8).unwrap_or(0);
            let sp = u.int_in_range(0..=16).unwrap_or(0);
            let li = u.arbitrary().unwrap_or(0);
            let li2 = u.arbitrary().unwrap_or(0);
            let ls1 = arb_str(&mut u, 32);
            let ls2 = arb_str(&mut u, 32);
            let si = u.int_in_range(0..=16).unwrap_or(0);
            let eff = u.arbitrary().unwrap_or(0);
            if let Ok(token) = forge_integrity_cursor_v1_for_fuzz(
                &guard.conn,
                &checks,
                ci,
                sp,
                li,
                li2,
                &ls1,
                &ls2,
                si,
                eff,
            ) {
                let _ = decode_integrity_cursor_v1_for_fuzz(&guard.conn, &token, &checks);
                if let Ok(mut req) = DataPlaneIntegrityRequestV1::new(checks, 10, 5) {
                    req.resume_cursor = Some(token);
                    let _ = inspect_data_plane_integrity(&guard.db_path, req);
                }
            }
        }
        _ => {
            // MAC-valid `fdbdpi1` framing around arbitrary JSON/payload bytes.
            if let Ok(token) = forge_raw_integrity_cursor_v1_for_fuzz(&guard.conn, payload) {
                let _ = decode_integrity_cursor_v1_for_fuzz(&guard.conn, &token, &checks);
                if let Ok(mut req) = DataPlaneIntegrityRequestV1::new(checks, 10, 5) {
                    req.resume_cursor = Some(token);
                    let _ = inspect_data_plane_integrity(&guard.db_path, req);
                }
            }
        }
    }
});
