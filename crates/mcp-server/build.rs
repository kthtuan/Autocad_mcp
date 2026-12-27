use std::process::Command;

fn git_stdout(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    // Re-evaluate provenance whenever HEAD, refs, or working-tree state changes.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/index");
    println!("cargo:rerun-if-env-changed=MCP_BUILD_GIT_COMMIT");
    println!("cargo:rerun-if-env-changed=MCP_BUILD_GIT_TREE_STATE");

    let commit = std::env::var("MCP_BUILD_GIT_COMMIT")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| git_stdout(&["rev-parse", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_string());

    let tree_state = std::env::var("MCP_BUILD_GIT_TREE_STATE")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            git_stdout(&["status", "--porcelain"]).map(|s| {
                if s.is_empty() {
                    "clean".to_string()
                } else {
                    format!("dirty({})", s.lines().count())
                }
            })
        })
        .unwrap_or_else(|| "unknown".to_string());

    println!("cargo:rustc-env=MCP_BUILD_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=MCP_BUILD_GIT_TREE_STATE={tree_state}");
}
