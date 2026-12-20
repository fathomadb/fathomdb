#![no_main]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use arbitrary::Unstructured;
use clap::Parser;
use fathomdb_cli::{engine_error_to_outcome, outcome_to_exit_code, Cli};
use fathomdb_engine::{
    inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1,
    EmbedderChoice, Engine, InitialState, PreparedWrite, SourceId,
};
use libfuzzer_sys::fuzz_target;
use tempfile::TempDir;

const ALLOWED_EXIT_CODES: &[i32] = &[0, 64, 65, 66, 70, 71];

struct CliFixture {
    _dir: TempDir,
    clean_db: PathBuf,
    writer_locked_db: PathBuf,
    _writer_holder: Engine,
    reader_held_db: PathBuf,
    _reader_holder: Engine,
    corrupt_db: PathBuf,
}

fn fixture() -> &'static CliFixture {
    static FIX: OnceLock<CliFixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_cli_doctor_and_config");

        let seed = |p: &Path| {
            let e = Engine::open_with_choice(p, EmbedderChoice::None).expect("open seed").engine;
            e.write(&[PreparedWrite::Node {
                kind: "doc".to_string(),
                body: "cli fuzz seed doc".to_string(),
                source_id: SourceId::new("src-cli").expect("src"),
                logical_id: Some("doc-1".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .expect("seed write");
            e.close().expect("close seed");
        };

        let clean_db = dir.path().join("clean.sqlite");
        seed(&clean_db);

        let writer_locked_db = dir.path().join("writer_locked.sqlite");
        seed(&writer_locked_db);
        let writer_holder = Engine::open_with_choice(&writer_locked_db, EmbedderChoice::None)
            .expect("hold writer")
            .engine;

        let reader_held_db = dir.path().join("reader_held.sqlite");
        seed(&reader_held_db);
        let reader_holder = Engine::open_readonly(&reader_held_db).expect("hold reader").engine;

        let corrupt_db = dir.path().join("corrupt.sqlite");
        fs::write(&corrupt_db, b"not a valid sqlite database header").expect("write corrupt");

        CliFixture {
            _dir: dir,
            clean_db,
            writer_locked_db,
            _writer_holder: writer_holder,
            reader_held_db,
            _reader_holder: reader_holder,
            corrupt_db,
        }
    })
}

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    let raw: String = u.arbitrary().unwrap_or_default();
    raw.chars().filter(|c| *c != '\0').take(max_len).collect()
}

fn all_checks() -> Vec<DataPlaneIntegrityCheckV1> {
    vec![
        DataPlaneIntegrityCheckV1::DependencyChain,
        DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
        DataPlaneIntegrityCheckV1::ProjectionGeneration,
        DataPlaneIntegrityCheckV1::MutationReadiness,
        DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
    ]
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 2 {
        return;
    }
    let fix = fixture();
    let mut u = Unstructured::new(data);
    let mode: u8 = u.int_in_range(0..=2).unwrap_or(0);

    match mode {
        // Mode 0: Arbitrary argv slice parsing via Cli::try_parse_from.
        0 => {
            let argc = u.int_in_range(1..=10).unwrap_or(1);
            let mut argv = Vec::with_capacity(argc + 1);
            argv.push("fathomdb".to_string());
            for _ in 0..argc {
                argv.push(arb_str(&mut u, 48));
            }
            let _ = Cli::try_parse_from(&argv);
        }
        // Mode 1: Grammar-guided subcommand parsing across real CLI verbs (never invoking GPU verbs in-process).
        1 => {
            let verb: u8 = u.int_in_range(0..=8).unwrap_or(0);
            let db_arg = "/tmp/fathomdb-cli-fuzz-dummy.sqlite".to_string();
            let argv: Vec<String> = match verb {
                0 => {
                    let mut v = vec![
                        "fathomdb".to_string(),
                        "doctor".to_string(),
                        "data-plane-integrity".to_string(),
                    ];
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--resume".to_string());
                        v.push(arb_str(&mut u, 96));
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--max-work".to_string());
                        v.push(u.arbitrary::<u32>().unwrap_or(100).to_string());
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--max-findings".to_string());
                        v.push(u.arbitrary::<u32>().unwrap_or(10).to_string());
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--check".to_string());
                        v.push(arb_str(&mut u, 32));
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--unbounded".to_string());
                    }
                    if u.arbitrary().unwrap_or(true) {
                        v.push("--json".to_string());
                    }
                    v.push(db_arg);
                    v
                }
                1 => {
                    let mut v = vec![
                        "fathomdb".to_string(),
                        "doctor".to_string(),
                        "dump-mutations".to_string(),
                        arb_str(&mut u, 24),
                    ];
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--after-id".to_string());
                        v.push(u.arbitrary::<i64>().unwrap_or(0).to_string());
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--limit".to_string());
                        v.push(u.arbitrary::<usize>().unwrap_or(10).to_string());
                    }
                    if u.arbitrary().unwrap_or(true) {
                        v.push("--json".to_string());
                    }
                    v.push(db_arg);
                    v
                }
                2 => {
                    let mut v =
                        vec!["fathomdb".to_string(), "doctor".to_string(), "compact".to_string()];
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--max-pages".to_string());
                        v.push(u.arbitrary::<u32>().unwrap_or(64).to_string());
                    }
                    if u.arbitrary().unwrap_or(true) {
                        v.push("--json".to_string());
                    }
                    v.push(db_arg);
                    v
                }
                3 => {
                    let mut v =
                        vec!["fathomdb".to_string(), "doctor".to_string(), "status".to_string()];
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--wal-warn-bytes".to_string());
                        v.push(u.arbitrary::<u64>().unwrap_or(1).to_string());
                    }
                    if u.arbitrary().unwrap_or(true) {
                        v.push("--json".to_string());
                    }
                    v.push(db_arg);
                    v
                }
                4 => {
                    let mut v = vec![
                        "fathomdb".to_string(),
                        "doctor".to_string(),
                        "safe-export".to_string(),
                        "/tmp/fathomdb-cli-fuzz-out.sqlite".to_string(),
                    ];
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--manifest".to_string());
                        v.push("/tmp/fathomdb-cli-fuzz-manifest.json".to_string());
                    }
                    if u.arbitrary().unwrap_or(true) {
                        v.push("--json".to_string());
                    }
                    v.push(db_arg);
                    v
                }
                5 => vec![
                    "fathomdb".to_string(),
                    "export".to_string(),
                    "--out".to_string(),
                    "/tmp/fathomdb-cli-fuzz-exp".to_string(),
                    "--json".to_string(),
                    db_arg,
                ],
                6 => vec![
                    "fathomdb".to_string(),
                    "import".to_string(),
                    "--in".to_string(),
                    "/tmp/fathomdb-cli-fuzz-exp".to_string(),
                    "--json".to_string(),
                    db_arg,
                ],
                7 => {
                    let mut v = vec!["fathomdb".to_string(), "migrate".to_string()];
                    match u.int_in_range(0..=3).unwrap_or(0) {
                        0 => {
                            v.push("--backup-dir".to_string());
                            v.push("/tmp/fathomdb-cli-fuzz-bak".to_string());
                        }
                        1 => v.push("--plan".to_string()),
                        2 => v.push("--dry-run".to_string()),
                        _ => {
                            v.push("--restore".to_string());
                            v.push("/tmp/fathomdb-cli-fuzz-bak/old.sqlite".to_string());
                        }
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--allow-current".to_string());
                    }
                    v.push("--json".to_string());
                    v.push(db_arg);
                    v
                }
                _ => {
                    let mut v = vec!["fathomdb".to_string(), "recover".to_string()];
                    if u.arbitrary().unwrap_or(true) {
                        v.push("--accept-data-loss".to_string());
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--truncate-wal".to_string());
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--complete-erasures".to_string());
                    }
                    if u.arbitrary().unwrap_or(false) {
                        v.push("--excise-source".to_string());
                        v.push(arb_str(&mut u, 24));
                    }
                    v.push("--json".to_string());
                    v.push(db_arg);
                    v
                }
            };
            let _ = Cli::try_parse_from(&argv);
        }
        // Mode 2: Silent in-process DB-bound seam fuzzing (zero stdout spam, zero GPU/nvidia-smi).
        _ => {
            let db_path = match u.int_in_range(0..=3).unwrap_or(0) {
                0 => &fix.clean_db,
                1 => &fix.writer_locked_db,
                2 => &fix.reader_held_db,
                _ => &fix.corrupt_db,
            };
            let max_work = u.int_in_range(0..=10_005u32).unwrap_or(100);
            let max_findings = u.int_in_range(0..=105u32).unwrap_or(10);
            let checks_mask: u8 = u.arbitrary().unwrap_or(0x1F);
            let mut checks = Vec::new();
            for (idx, chk) in all_checks().into_iter().enumerate() {
                if (checks_mask & (1 << idx)) != 0 {
                    checks.push(chk);
                }
            }
            let resume_cursor =
                if u.arbitrary().unwrap_or(true) { Some(arb_str(&mut u, 160)) } else { None };
            let unbounded = u.arbitrary().unwrap_or(false);

            let req = DataPlaneIntegrityRequestV1 {
                schema_version: 1,
                checks,
                max_work_units: max_work,
                max_findings,
                resume_cursor,
                unbounded,
            };

            let res = inspect_data_plane_integrity(db_path, req);
            if let Err(err) = res {
                let outcome = engine_error_to_outcome(&err);
                let code = outcome_to_exit_code(outcome);
                assert!(
                    ALLOWED_EXIT_CODES.contains(&code),
                    "outcome_to_exit_code returned disallowed code {code} for {err:?}"
                );
            }
        }
    }
});
