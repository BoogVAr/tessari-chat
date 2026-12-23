//! Real llama.cpp install round-trip (manual evidence tool, not CI):
//! checks the releases API, installs the newest macOS build into a temp
//! engines root, smoke-runs `--version`, then removes the install.
//!
//! Run: cargo run -p tessari-chat-infrastructure --example install_llamacpp_smoke

use tessari_chat_infrastructure::engines::{
    install_llamacpp, latest_macos_release, remove_install,
};

#[tokio::main]
async fn main() {
    let release = match latest_macos_release().await {
        Ok(Some(release)) => release,
        Ok(None) => {
            eprintln!("no macOS build found in the recent llama.cpp releases");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("release check failed: {error}");
            std::process::exit(1);
        }
    };
    println!(
        "newest installable build: {} ({} bytes)",
        release.tag, release.asset_size
    );

    let engines_root = std::env::temp_dir().join("tessari-chat-install-smoke");
    let installed = match install_llamacpp(&release, &engines_root).await {
        Ok(installed) => installed,
        Err(error) => {
            eprintln!("install failed: {error}");
            std::process::exit(1);
        }
    };
    println!("installed at: {}", installed.install_path.display());
    println!("smoke version line: {}", installed.version_line);

    if let Err(error) = remove_install(&installed.install_path).await {
        eprintln!("remove failed: {error}");
        std::process::exit(1);
    }
    println!("removed ok — round-trip complete");
}
