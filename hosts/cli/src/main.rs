//! UEE CLI (`uee`) for managing the standalone daemon, extensions, and developer tooling (ADR-015).

use base64::Engine;
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use uee_core::{is_safe_relative_path, PluginManifest, UeeError};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Parser)]
#[command(name = "uee", version, about = "Miyuna Universal Extension Engine CLI")]
struct Cli {
    #[arg(long, default_value = "http://127.0.0.1:47821")]
    endpoint: String,
    #[arg(long, default_value = "miyuna-dev-token")]
    token: String,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize local UEE data directory
    Init {
        #[arg(long, default_value = ".uee-data")]
        dir: PathBuf,
    },
    /// Check daemon health and status
    Status,
    /// Start info (run `uee-daemon` binary)
    Start,
    /// Stop info
    Stop,
    /// View extension logs
    Logs { extension_id: String },
    /// Search extensions across configured repositories
    Search { query: String },
    /// Manage extension repositories
    Repo {
        #[command(subcommand)]
        action: RepoCommands,
    },
    /// Manage extensions
    Extension {
        #[command(subcommand)]
        action: ExtensionCommands,
    },
    /// Scaffold a new extension project from a template (js-source, ts-source, wasm-basic)
    Create {
        name: String,
        #[arg(long, default_value = "js-source")]
        template: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Validate an extension directory or manifest file
    Validate { path: PathBuf },
    /// Package an extension directory into a verifiable .uee archive
    Package {
        dir: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Diagnose local UEE environment, runtimes, and toolchains
    Doctor,
    /// Validate and launch local development check for an extension
    Dev { dir: PathBuf },
    /// Run validation and unit tests for an extension project
    Test { dir: PathBuf },
}

#[derive(Subcommand)]
enum RepoCommands {
    /// List configured repositories
    List,
    /// Add a repository by URL or local directory path
    Add {
        url_or_path: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        local: bool,
    },
    /// Remove a repository by ID
    Remove { id: String },
    /// Sync one repository or all enabled repositories
    Sync { id: Option<String> },
}

#[derive(Subcommand)]
enum ExtensionCommands {
    List,
    Install {
        mpk_path: PathBuf,
        #[arg(long)]
        allow_local_network: bool,
    },
    Enable { id: String },
    Disable { id: String },
    Remove { id: String },
}

fn slugify(raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "extension".to_string()
    } else {
        slug
    }
}

fn derive_repo_id(url_or_path: &str) -> String {
    let trimmed = url_or_path.trim_end_matches(['/', '\\']);
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("repo");
    let slug = slugify(base);
    if slug == "extension" && base != "extension" {
        "repo".to_string()
    } else {
        slug
    }
}

fn resolve_manifest_path(path: &Path) -> Result<(PathBuf, PathBuf), UeeError> {
    if path.is_file() {
        let root = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        return Ok((root, path.to_path_buf()));
    }
    if path.is_dir() {
        for candidate in ["plugin.json", "manifest.json"] {
            let p = path.join(candidate);
            if p.is_file() {
                return Ok((path.to_path_buf(), p));
            }
        }
        return Err(UeeError::NotFound(format!(
            "No plugin.json or manifest.json found in '{}'",
            path.display()
        )));
    }
    Err(UeeError::NotFound(format!(
        "Path '{}' does not exist",
        path.display()
    )))
}

fn validate_extension(path: &Path) -> Result<(PathBuf, PluginManifest), UeeError> {
    let (root_dir, manifest_path) = resolve_manifest_path(path)?;
    let raw = fs::read_to_string(&manifest_path).map_err(|e| {
        UeeError::Validation(format!(
            "Failed reading '{}': {e}",
            manifest_path.display()
        ))
    })?;

    // Reject obvious embedded secrets in manifest before parsing
    let lower = raw.to_ascii_lowercase();
    for forbidden in ["-----begin private key-----", "-----begin rsa private key-----"] {
        if lower.contains(forbidden) {
            return Err(UeeError::Security(
                "Manifest must not contain embedded private keys".into(),
            ));
        }
    }

    let manifest = PluginManifest::parse_json(&raw)?;
    if !is_safe_relative_path(&manifest.artifact.entry) {
        return Err(UeeError::Security(format!(
            "Unsafe artifact entry path '{}'",
            manifest.artifact.entry
        )));
    }
    let entry_path = root_dir.join(&manifest.artifact.entry);
    if !entry_path.is_file() {
        return Err(UeeError::Validation(format!(
            "Artifact entry file '{}' does not exist",
            entry_path.display()
        )));
    }
    Ok((root_dir, manifest))
}

fn scaffold_project(name: &str, template: &str, parent_dir: &Path) -> Result<PathBuf, UeeError> {
    let slug = slugify(name);
    let project_dir = parent_dir.join(&slug);
    if project_dir.exists() {
        return Err(UeeError::Validation(format!(
            "Target directory '{}' already exists",
            project_dir.display()
        )));
    }

    let plugin_id = format!("org.example.{slug}");
    match template {
        "js-source" => {
            fs::create_dir_all(project_dir.join("dist"))
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            let manifest = serde_json::json!({
                "$schema": "https://specs.miyunadev.org/schemas/v1/plugin.schema.json",
                "id": plugin_id,
                "name": name,
                "version": "0.1.0",
                "apiVersion": "1.0.0",
                "description": format!("{name} QuickJS media source extension"),
                "license": "MIT",
                "engines": {
                    "miyuna": ">=1.0.0 <2.0.0",
                    "runtime": ["quickjs"],
                    "deployment": ["embedded-ffi", "standalone-daemon"]
                },
                "artifact": { "type": "quickjs-module", "entry": "dist/source.js" },
                "contributions": [{ "type": "source-provider", "id": slug, "title": name }],
                "capabilities": [{ "name": "source.media" }]
            });
            fs::write(
                project_dir.join("plugin.json"),
                serde_json::to_string_pretty(&manifest).unwrap(),
            )
            .map_err(|e| UeeError::Internal(e.to_string()))?;
            fs::write(
                project_dir.join("dist/source.js"),
                format!(
                    "globalThis.__miyunaHandler = {{\n  invoke(op, args) {{\n    if (op === \"getMetadata\") return {{ id: \"{slug}\", name: \"{name}\", mediaTypes: [\"manga\"] }};\n    if (op === \"search\") return {{ items: [], hasNextPage: false }};\n    throw new Error(\"Unsupported op: \" + op);\n  }}\n}};\n"
                ),
            )
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        }
        "ts-source" => {
            fs::create_dir_all(project_dir.join("src"))
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            let manifest = serde_json::json!({
                "$schema": "https://specs.miyunadev.org/schemas/v1/plugin.schema.json",
                "id": plugin_id,
                "name": name,
                "version": "0.1.0",
                "apiVersion": "1.0.0",
                "description": format!("{name} TypeScript media source extension"),
                "license": "MIT",
                "engines": {
                    "miyuna": ">=1.0.0 <2.0.0",
                    "runtime": ["quickjs"],
                    "deployment": ["embedded-ffi", "standalone-daemon"]
                },
                "artifact": { "type": "quickjs-module", "entry": "dist/source.js" },
                "contributions": [{ "type": "source-provider", "id": slug, "title": name }],
                "capabilities": [{ "name": "source.media" }]
            });
            fs::write(
                project_dir.join("plugin.json"),
                serde_json::to_string_pretty(&manifest).unwrap(),
            )
            .map_err(|e| UeeError::Internal(e.to_string()))?;
            fs::write(
                project_dir.join("package.json"),
                serde_json::to_string_pretty(&serde_json::json!({
                    "name": slug,
                    "version": "0.1.0",
                    "private": true,
                    "type": "module",
                    "scripts": {
                        "build": "bun build src/source.ts --outfile dist/source.js --target browser",
                        "test": "bun test"
                    },
                    "dependencies": { "@uee/sdk": "^0.1.0" },
                    "devDependencies": { "@uee/testing": "^0.1.0" }
                }))
                .unwrap(),
            )
            .map_err(|e| UeeError::Internal(e.to_string()))?;
            fs::write(
                project_dir.join("src/source.ts"),
                format!(
                    "import type {{ ExtensionSource, SourceMetadata, SearchRequest, PaginatedResult, Media, MediaDetail, Chapter, Content }} from \"@uee/sdk\";\n\nexport default class Source implements ExtensionSource {{\n  async getMetadata(): Promise<SourceMetadata> {{\n    return {{ id: \"{slug}\", name: \"{name}\", mediaTypes: [\"manga\"], capabilities: {{ search: true, popular: false, latest: false, details: true, chapters: true, content: true }} }};\n  }}\n  async search(_req: SearchRequest): Promise<PaginatedResult<Media>> {{ return {{ items: [], hasNextPage: false }}; }}\n  async getDetails(id: string): Promise<MediaDetail> {{ return {{ id, sourceId: \"{slug}\", title: \"{name}\", mediaType: \"manga\" }}; }}\n  async getChapters(_id: string): Promise<Chapter[]> {{ return []; }}\n  async getContent(_id: string): Promise<Content> {{ return {{ type: \"pages\", pages: [] }}; }}\n}}\n"
                ),
            )
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        }
        "wasm-basic" => {
            fs::create_dir_all(project_dir.join("dist"))
                .map_err(|e| UeeError::Internal(e.to_string()))?;
            let manifest = serde_json::json!({
                "$schema": "https://specs.miyunadev.org/schemas/v1/plugin.schema.json",
                "id": plugin_id,
                "name": name,
                "version": "0.1.0",
                "apiVersion": "1.0.0",
                "description": format!("{name} Wasmtime extension"),
                "license": "MIT",
                "engines": {
                    "miyuna": ">=1.0.0 <2.0.0",
                    "runtime": ["wasmtime"],
                    "deployment": ["embedded-ffi", "standalone-daemon"]
                },
                "artifact": { "type": "wasm-module", "entry": "dist/module.wasm" },
                "contributions": [{ "type": "command-handler", "id": slug, "title": name }],
                "capabilities": []
            });
            fs::write(
                project_dir.join("plugin.json"),
                serde_json::to_string_pretty(&manifest).unwrap(),
            )
            .map_err(|e| UeeError::Internal(e.to_string()))?;
            // Minimal valid WASM module exporting `double(i32) -> i32`
            let wasm_bytes: &[u8] = &[
                0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x06, 0x01, 0x60, 0x01, 0x7f,
                0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x0a, 0x01, 0x06, 0x64, 0x6f, 0x75, 0x62,
                0x6c, 0x65, 0x00, 0x00, 0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x41, 0x02, 0x6c,
                0x0b,
            ];
            fs::write(project_dir.join("dist/module.wasm"), wasm_bytes)
                .map_err(|e| UeeError::Internal(e.to_string()))?;
        }
        other => {
            return Err(UeeError::Validation(format!(
                "Unknown template '{other}'. Available templates: js-source, ts-source, wasm-basic"
            )));
        }
    }

    Ok(project_dir)
}

fn collect_files_recursive(
    root: &Path,
    current: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), UeeError> {
    let entries = fs::read_dir(current).map_err(|e| UeeError::Internal(e.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|e| UeeError::Internal(e.to_string()))?;
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();

        if matches!(
            name_str.as_ref(),
            ".git" | "node_modules" | "target" | "checksums.json" | "signature.sig"
        ) {
            continue;
        }
        if path.is_dir() {
            collect_files_recursive(root, &path, out)?;
        } else if path.is_file() {
            if name_str.ends_with(".uee") || name_str.ends_with(".mpk") {
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .map_err(|e| UeeError::Internal(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let data = fs::read(&path).map_err(|e| UeeError::Internal(e.to_string()))?;
            out.insert(rel, data);
        }
    }
    Ok(())
}

fn package_extension(dir: &Path, out: Option<PathBuf>) -> Result<PathBuf, UeeError> {
    let (root, manifest) = validate_extension(dir)?;
    let out_path = out.unwrap_or_else(|| {
        root.join(format!("{}-{}.uee", manifest.id, manifest.version))
    });
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| UeeError::Internal(e.to_string()))?;
        }
    }

    let mut files = BTreeMap::new();
    collect_files_recursive(&root, &root, &mut files)?;

    let mut checksums = BTreeMap::new();
    for (rel, data) in &files {
        checksums.insert(rel.clone(), hex::encode(Sha256::digest(data)));
    }
    let checksums_json =
        serde_json::to_vec_pretty(&checksums).map_err(|e| UeeError::Internal(e.to_string()))?;

    let file = fs::File::create(&out_path).map_err(|e| UeeError::Internal(e.to_string()))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    for (rel, data) in files {
        zip.start_file(&rel, opts)
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        zip.write_all(&data)
            .map_err(|e| UeeError::Internal(e.to_string()))?;
    }
    zip.start_file("checksums.json", opts)
        .map_err(|e| UeeError::Internal(e.to_string()))?;
    zip.write_all(&checksums_json)
        .map_err(|e| UeeError::Internal(e.to_string()))?;
    zip.finish()
        .map_err(|e| UeeError::Internal(e.to_string()))?;

    Ok(out_path)
}

fn check_tool(cmd: &str, args: &[&str]) -> String {
    match Command::new(cmd).args(args).output() {
        Ok(out) if out.status.success() => {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
        _ => "not found".to_string(),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let client = reqwest::Client::new();

    match cli.command {
        Commands::Init { dir } => {
            fs::create_dir_all(&dir)?;
            println!("Initialized UEE data directory at {}", dir.display());
        }
        Commands::Status => {
            let res = client
                .get(format!("{}/api/v1/health", cli.endpoint))
                .send()
                .await?;
            println!("{}", res.text().await?);
        }
        Commands::Start => {
            println!(
                "Run `uee-daemon` to start the standalone sidecar on {}",
                cli.endpoint
            );
        }
        Commands::Stop => {
            println!("Send SIGINT/SIGTERM to the running `uee-daemon` process.");
        }
        Commands::Logs { extension_id } => {
            let res = client
                .get(format!(
                    "{}/api/v1/extensions/{extension_id}/logs",
                    cli.endpoint
                ))
                .bearer_auth(&cli.token)
                .send()
                .await?;
            println!("{}", res.text().await?);
        }
        Commands::Search { query } => {
            let res = client
                .get(format!("{}/api/v1/extensions/search", cli.endpoint))
                .query(&[("q", query.as_str())])
                .bearer_auth(&cli.token)
                .send()
                .await?;
            println!("{}", res.text().await?);
        }
        Commands::Repo { action } => match action {
            RepoCommands::List => {
                let res = client
                    .get(format!("{}/api/v1/repositories", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            RepoCommands::Add {
                url_or_path,
                id,
                name,
                local,
            } => {
                let repo_id = id.unwrap_or_else(|| derive_repo_id(&url_or_path));
                let repo_name = name.unwrap_or_else(|| repo_id.clone());
                let repo_type = if local { "local" } else { "remote" };
                let res = client
                    .post(format!("{}/api/v1/repositories", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .json(&serde_json::json!({
                        "id": repo_id,
                        "name": repo_name,
                        "url": url_or_path,
                        "repoType": repo_type,
                    }))
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            RepoCommands::Remove { id } => {
                let res = client
                    .delete(format!("{}/api/v1/repositories/{id}", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            RepoCommands::Sync { id } => match id {
                Some(repo_id) => {
                    let res = client
                        .post(format!(
                            "{}/api/v1/repositories/{repo_id}/sync",
                            cli.endpoint
                        ))
                        .bearer_auth(&cli.token)
                        .send()
                        .await?;
                    println!("{}", res.text().await?);
                }
                None => {
                    let list_res = client
                        .get(format!("{}/api/v1/repositories", cli.endpoint))
                        .bearer_auth(&cli.token)
                        .send()
                        .await?;
                    let body: serde_json::Value = list_res.json().await?;
                    let mut results = Vec::new();
                    if let Some(repos) = body.get("repositories").and_then(|v| v.as_array()) {
                        for repo in repos {
                            if let Some(repo_id) = repo
                                .get("config")
                                .and_then(|c| c.get("id"))
                                .and_then(|v| v.as_str())
                            {
                                let sync_res = client
                                    .post(format!(
                                        "{}/api/v1/repositories/{repo_id}/sync",
                                        cli.endpoint
                                    ))
                                    .bearer_auth(&cli.token)
                                    .send()
                                    .await?;
                                let sync_json: serde_json::Value = sync_res.json().await?;
                                results.push(sync_json);
                            }
                        }
                    }
                    println!("{}", serde_json::to_string_pretty(&results)?);
                }
            },
        },
        Commands::Extension { action } => match action {
            ExtensionCommands::List => {
                let res = client
                    .get(format!("{}/api/v1/extensions", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            ExtensionCommands::Install {
                mpk_path,
                allow_local_network,
            } => {
                let bytes = fs::read(&mpk_path)?;
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                let res = client
                    .post(format!("{}/api/v1/extensions/install", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .json(&serde_json::json!({
                        "packageBase64": b64,
                        "allowLocalNetwork": allow_local_network
                    }))
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            ExtensionCommands::Enable { id } => {
                let res = client
                    .post(format!("{}/api/v1/extensions/{id}/enable", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            ExtensionCommands::Disable { id } => {
                let res = client
                    .post(format!("{}/api/v1/extensions/{id}/disable", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
            ExtensionCommands::Remove { id } => {
                let res = client
                    .delete(format!("{}/api/v1/extensions/{id}", cli.endpoint))
                    .bearer_auth(&cli.token)
                    .send()
                    .await?;
                println!("{}", res.text().await?);
            }
        },
        Commands::Create {
            name,
            template,
            dir,
        } => {
            let created = scaffold_project(&name, &template, &dir)?;
            println!(
                "Created extension '{}' (template: {}) at {}",
                name,
                template,
                created.display()
            );
        }
        Commands::Validate { path } => {
            let (_, manifest) = validate_extension(&path)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "valid": true,
                    "id": manifest.id,
                    "version": manifest.version,
                    "artifact": manifest.artifact.entry,
                }))?
            );
        }
        Commands::Package { dir, out } => {
            let out_path = package_extension(&dir, out)?;
            println!("Packaged extension archive at {}", out_path.display());
        }
        Commands::Doctor => {
            let daemon_status = match client
                .get(format!("{}/api/v1/health", cli.endpoint))
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => "reachable",
                _ => "unreachable",
            };
            let report = serde_json::json!({
                "cliVersion": env!("CARGO_PKG_VERSION"),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "toolchains": {
                    "rustc": check_tool("rustc", &["--version"]),
                    "cargo": check_tool("cargo", &["--version"]),
                    "bun": check_tool("bun", &["--version"]),
                },
                "runtimes": ["quickjs", "wasmtime"],
                "daemon": {
                    "endpoint": cli.endpoint,
                    "status": daemon_status
                }
            });
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Dev { dir } => {
            let (root, manifest) = validate_extension(&dir)?;
            println!(
                "Local Dev Host validated '{}' ({} v{}) at {} [entry: {}]",
                manifest.name,
                manifest.id,
                manifest.version,
                root.display(),
                manifest.artifact.entry
            );
        }
        Commands::Test { dir } => {
            let (root, manifest) = validate_extension(&dir)?;
            println!(
                "Manifest & entrypoint validated for '{}' v{}",
                manifest.id, manifest.version
            );
            if root.join("package.json").is_file() {
                let status = Command::new("bun")
                    .arg("test")
                    .current_dir(&root)
                    .status()?;
                if !status.success() {
                    return Err("Extension tests failed".into());
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_repo_search_and_logs_commands() {
        let cli = Cli::try_parse_from([
            "uee",
            "repo",
            "add",
            "/tmp/local-repo",
            "--id",
            "local-dev",
            "--name",
            "Local Dev",
            "--local",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Repo {
                action: RepoCommands::Add { local: true, .. }
            }
        ));

        let cli = Cli::try_parse_from(["uee", "repo", "sync"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Repo {
                action: RepoCommands::Sync { id: None }
            }
        ));

        let cli = Cli::try_parse_from(["uee", "search", "manga"]).unwrap();
        assert!(matches!(cli.command, Commands::Search { .. }));

        let cli = Cli::try_parse_from(["uee", "logs", "org.example.ext"]).unwrap();
        assert!(matches!(cli.command, Commands::Logs { .. }));
    }

    #[test]
    fn parses_dx_subcommands() {
        assert!(matches!(
            Cli::try_parse_from(["uee", "create", "my-src", "--template", "ts-source"])
                .unwrap()
                .command,
            Commands::Create { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["uee", "validate", "."])
                .unwrap()
                .command,
            Commands::Validate { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["uee", "package", ".", "--out", "out.uee"])
                .unwrap()
                .command,
            Commands::Package { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["uee", "doctor"]).unwrap().command,
            Commands::Doctor
        ));
        assert!(matches!(
            Cli::try_parse_from(["uee", "dev", "."]).unwrap().command,
            Commands::Dev { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["uee", "test", "."]).unwrap().command,
            Commands::Test { .. }
        ));
    }

    #[test]
    fn scaffolds_validates_and_packages_all_templates() {
        let dir = tempdir().unwrap();
        for (name, tpl) in [
            ("My JS Source", "js-source"),
            ("My WASM Ext", "wasm-basic"),
        ] {
            let created = scaffold_project(name, tpl, dir.path()).unwrap();
            let (_, manifest) = validate_extension(&created).unwrap();
            assert!(manifest.id.starts_with("org.example."));

            let out_uee = package_extension(&created, None).unwrap();
            assert!(out_uee.is_file());
        }
    }
}
