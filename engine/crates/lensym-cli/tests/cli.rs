//! Runs the `lensym` binary on each bundled scenario. The expected hashes are pinned
//! outputs of the current engine, not independent facts: they change whenever the
//! engine's behaviour changes, and then must be re-pinned on purpose.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SEED: &str = "7";
const PATHS: &str = "8";

fn run(name: &str) -> (Output, PathBuf) {
    let scenario =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../../scenarios/{name}.json"));
    let out = std::env::temp_dir().join(format!("lensym-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let o = Command::new(env!("CARGO_BIN_EXE_lensym"))
        .arg("run")
        .arg(scenario)
        .args(["--seed", SEED, "--paths", PATHS, "--out"])
        .arg(&out)
        .output()
        .unwrap();
    (o, out)
}

fn check(name: &str, hash: &str) {
    let (o, out) = run(name);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["resultHash"], hash);
    assert_eq!(v["pathsCompleted"], 8);
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn price_crash() {
    check(
        "price-crash",
        "98c8b7ef900669d72e911cce13bc67edc54e63783e5eff4d6425e76d6a751cf1",
    );
}

#[test]
fn delayed_oracle() {
    check(
        "delayed-oracle",
        "7f492cc690f155b49b4490a79fff8e871caac69973f5a3704a527cfda9419cf0",
    );
}

#[test]
fn bridge_outage() {
    check(
        "bridge-outage",
        "144f23b4183e8f762830085cc9931363fc532878e279e1f839befb5369f6f160",
    );
}

#[test]
fn morpho_price_crash() {
    check(
        "morpho-price-crash",
        "4228da9911d8c29e34ebd73e91030e4e05eee8af5da7f15d9944ac90cb758084",
    );
}
