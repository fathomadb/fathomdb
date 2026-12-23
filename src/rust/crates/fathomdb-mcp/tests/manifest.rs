//! Manifest lint (MR-070.2) and rmcp confinement (design §3): the adapter
//! reaches FathomDB only through `fathomdb-sdk`, never `rusqlite`, and only
//! the protocol edge and the binary name rmcp.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn manifest() -> toml::Table {
    let text = fs::read_to_string(crate_dir().join("Cargo.toml")).unwrap();
    toml::from_str(&text).unwrap()
}

fn dependency_tables(manifest: &toml::Table) -> Vec<(String, toml::Table)> {
    let mut tables = Vec::new();
    for key in ["dependencies", "build-dependencies"] {
        if let Some(table) = manifest.get(key).and_then(toml::Value::as_table) {
            tables.push((key.to_string(), table.clone()));
        }
    }
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for (target, spec) in targets {
            for key in ["dependencies", "build-dependencies"] {
                if let Some(table) = spec.get(key).and_then(toml::Value::as_table) {
                    tables.push((format!("target.{target}.{key}"), table.clone()));
                }
            }
        }
    }
    tables
}

fn package_name(name: &str, spec: &toml::Value) -> String {
    spec.get("package").and_then(toml::Value::as_str).unwrap_or(name).to_string()
}

#[test]
fn fathomdb_sdk_is_the_only_fathomdb_dependency_and_rusqlite_is_absent() {
    let manifest = manifest();
    let mut saw_sdk = false;
    for (section, table) in dependency_tables(&manifest) {
        for (name, spec) in &table {
            let package = package_name(name, spec);
            if package == "fathomdb-sdk" {
                saw_sdk = true;
                continue;
            }
            assert!(
                !package.starts_with("fathomdb"),
                "[{section}] depends on {package}; only fathomdb-sdk is allowed (MR-070.2)"
            );
            assert!(
                !package.starts_with("rusqlite") && !package.starts_with("libsqlite3"),
                "[{section}] depends on {package}; the adapter must not reach SQLite"
            );
        }
    }
    assert!(saw_sdk, "fathomdb-sdk must be a dependency");
}

#[test]
fn features_only_forward_to_fathomdb_sdk() {
    let manifest = manifest();
    let features = manifest.get("features").and_then(toml::Value::as_table).unwrap();
    for (feature, members) in features {
        for member in members.as_array().unwrap() {
            let member = member.as_str().unwrap();
            if let Some((dependency, _)) = member.split_once('/') {
                let dependency = dependency.trim_start_matches("dep:").trim_end_matches('?');
                assert!(
                    !dependency.starts_with("fathomdb") || dependency == "fathomdb-sdk",
                    "feature {feature} reaches {dependency}"
                );
            }
        }
    }
}

#[test]
fn rmcp_is_pinned_exactly() {
    let manifest = manifest();
    let rmcp_version =
        manifest["dependencies"]["rmcp"].get("version").and_then(toml::Value::as_str).unwrap();
    assert!(
        rmcp_version.starts_with('='),
        "[dependencies].rmcp must be pinned with `=`, got {rmcp_version}"
    );

    let dev_rmcp_version =
        manifest["dev-dependencies"]["rmcp"].get("version").and_then(toml::Value::as_str).unwrap();
    assert!(
        dev_rmcp_version.starts_with('='),
        "[dev-dependencies].rmcp must be pinned with `=`, got {dev_rmcp_version}"
    );
    assert_eq!(
        dev_rmcp_version, rmcp_version,
        "[dev-dependencies].rmcp must match [dependencies].rmcp pin"
    );

    let macros_spec = &manifest["dependencies"]["rmcp-macros"];
    let macros_version = macros_spec
        .as_str()
        .or_else(|| macros_spec.get("version").and_then(toml::Value::as_str))
        .unwrap();
    assert!(
        macros_version.starts_with('='),
        "[dependencies].rmcp-macros must be pinned with `=`, got {macros_version}"
    );
    assert_eq!(
        macros_version, rmcp_version,
        "[dependencies].rmcp-macros must stay in exact lockstep with [dependencies].rmcp"
    );
}

fn is_forbidden_rmcp_feature(feature: &str) -> bool {
    feature == "auth"
        || feature == "transport-streamable-http"
        || feature.starts_with("transport-streamable-http-")
        || feature == "transport-sse"
        || feature.starts_with("transport-sse-")
}

fn all_dependency_tables(manifest: &toml::Table) -> Vec<(String, toml::Table)> {
    let mut tables = dependency_tables(manifest);
    if let Some(table) = manifest.get("dev-dependencies").and_then(toml::Value::as_table) {
        tables.push(("dev-dependencies".to_string(), table.clone()));
    }
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for (target, spec) in targets {
            if let Some(table) = spec.get("dev-dependencies").and_then(toml::Value::as_table) {
                tables.push((format!("target.{target}.dev-dependencies"), table.clone()));
            }
        }
    }
    tables
}

fn check_rmcp_forbidden_features(manifest: &toml::Table) -> Vec<String> {
    let mut violations = Vec::new();
    let mut rmcp_aliases = BTreeSet::from(["rmcp".to_string()]);
    for (section, table) in all_dependency_tables(manifest) {
        for (name, spec) in &table {
            if package_name(name, spec) != "rmcp" {
                continue;
            }
            rmcp_aliases.insert(name.clone());
            if let Some(features) = spec.get("features").and_then(toml::Value::as_array) {
                for feature in features.iter().filter_map(toml::Value::as_str) {
                    if is_forbidden_rmcp_feature(feature) {
                        violations.push(format!(
                            "[{section}].{name} enables forbidden rmcp feature `{feature}`"
                        ));
                    }
                }
            }
        }
    }
    if let Some(features) = manifest.get("features").and_then(toml::Value::as_table) {
        for (feature, members) in features {
            if let Some(arr) = members.as_array() {
                for member in arr.iter().filter_map(toml::Value::as_str) {
                    if let Some((dep, dep_feature)) = member.split_once('/') {
                        let dep = dep.trim_start_matches("dep:").trim_end_matches('?');
                        if rmcp_aliases.contains(dep) && is_forbidden_rmcp_feature(dep_feature) {
                            violations.push(format!(
                                "[features].{feature} forwards forbidden rmcp feature `{dep_feature}` via `{dep}`"
                            ));
                        }
                    }
                }
            }
        }
    }
    violations
}

#[test]
fn rmcp_forbids_http_sse_and_auth_features() {
    let manifest = manifest();
    let violations = check_rmcp_forbidden_features(&manifest);
    assert!(
        violations.is_empty(),
        "fathomdb-mcp must stay stdio-only and never enable rmcp auth/HTTP/SSE features:\n{}",
        violations.join("\n")
    );

    // Self-check that the guard catches forbidden prod, dev, exact/prefixed,
    // and renamed-alias forwarded features.
    let bad_manifest: toml::Table = toml::from_str(
        r#"
        [dependencies]
        rmcp = { version = "=3.9.0", features = ["server", "auth", "transport-streamable-http"] }
        rmcp_alt = { package = "rmcp", version = "=3.9.0", optional = true }
        [dev-dependencies]
        rmcp = { version = "=3.9.0", features = ["client", "transport-streamable-http-server", "transport-sse"] }
        [features]
        bad = ["rmcp/transport-sse-server", "rmcp_alt?/auth"]
        "#,
    )
    .unwrap();
    let bad_violations = check_rmcp_forbidden_features(&bad_manifest);
    assert_eq!(
        bad_violations.len(),
        6,
        "feature guard must catch auth, exact/prefixed HTTP/SSE, and renamed alias forwards: {bad_violations:?}"
    );
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_the_edge_and_main_name_rmcp() {
    let src = crate_dir().join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let allowed = [src.join("edge.rs"), src.join("main.rs")];
    let mut edge_names_rmcp = false;
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        let names_rmcp = text.contains("rmcp::") || text.contains("use rmcp");
        if allowed.contains(&file) {
            edge_names_rmcp |= file.ends_with("edge.rs") && names_rmcp;
            continue;
        }
        assert!(!names_rmcp, "{} names rmcp; only src/edge.rs and src/main.rs may", file.display());
    }
    assert!(edge_names_rmcp, "src/edge.rs must be the protocol edge built on rmcp");
}
