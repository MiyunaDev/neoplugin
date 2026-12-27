use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;
use uee_core::UeeError;

/// Configuration for the JVM sidecar subprocess runtime.
#[derive(Debug, Clone)]
pub struct JvmSidecarConfig {
    /// Executable command used to launch the JVM or sidecar wrapper (default: `"java"`).
    pub command: String,
    /// Additional arguments passed to the sidecar command.
    pub args: Vec<String>,
    /// Minimum required Java major version (default: `21`).
    pub min_java_version: u32,
    /// Minimum JVM heap size in megabytes (`-Xms`, default: `128`).
    pub min_heap_mb: u32,
    /// Maximum JVM heap size in megabytes (`-Xmx`, default: `3072`).
    pub max_heap_mb: u32,
    /// Per-invocation timeout in seconds (default: `120`).
    pub invocation_timeout_secs: u64,
    /// Whether to prepend standard JVM heap/encoding flags and `-jar <entry>`.
    /// Set to `false` when using a custom sidecar wrapper or test script.
    pub use_jvm_flags: bool,
}

impl Default for JvmSidecarConfig {
    fn default() -> Self {
        Self {
            command: "java".to_string(),
            args: Vec::new(),
            min_java_version: 21,
            min_heap_mb: 128,
            max_heap_mb: 3072,
            invocation_timeout_secs: 120,
            use_jvm_flags: true,
        }
    }
}

impl JvmSidecarConfig {
    /// Creates a configuration for a custom sidecar command without injecting `-Xms`/`-Xmx`/`-jar`.
    pub fn custom(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            command: command.into(),
            args,
            use_jvm_flags: false,
            ..Default::default()
        }
    }

    /// Builds the argument vector used to spawn the sidecar for the given entry artifact.
    pub fn build_spawn_args(&self, entry_path: &Path) -> Vec<String> {
        if !self.use_jvm_flags {
            return self.args.clone();
        }
        let mut out = vec![
            "-Dfile.encoding=UTF-8".to_string(),
            format!("-Xms{}m", self.min_heap_mb),
            format!("-Xmx{}m", self.max_heap_mb),
        ];
        out.extend(self.args.iter().cloned());
        out.push("-jar".to_string());
        out.push(entry_path.to_string_lossy().into_owned());
        out
    }
}

/// Parses the Java major version from `java -version` output.
///
/// Supports modern (`openjdk version "21.0.4"`, `java version "17.0.1"`, `"22-ea"`)
/// and legacy (`java version "1.8.0_412"`) version strings.
pub fn parse_java_major_version(output: &str) -> Option<u32> {
    let quote_start = output.find('"')?;
    let rest = &output[quote_start + 1..];
    let quote_end = rest.find('"')?;
    let version_str = rest[..quote_end].trim();
    if version_str.is_empty() {
        return None;
    }

    let core = version_str
        .split(['-', '+', '_'])
        .next()
        .unwrap_or(version_str);
    let mut parts = core.split('.');
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        // Legacy Java 1.x versioning (e.g. 1.8.0 -> 8)
        parts.next().and_then(|s| s.parse().ok()).or(Some(1))
    } else {
        Some(first)
    }
}

/// Runs `<command> -version` and verifies that the installed Java major version meets `min_version`.
pub async fn verify_java_version(command: &str, min_version: u32) -> Result<u32, UeeError> {
    let output = Command::new(command)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| UeeError::NotFound(format!("Failed executing '{command} -version': {e}")))?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let combined = format!("{stderr}\n{stdout}");

    let major = parse_java_major_version(&combined).ok_or_else(|| {
        UeeError::Validation(format!(
            "Could not parse Java version from '{command} -version' output: {combined}"
        ))
    })?;

    if major < min_version {
        return Err(UeeError::CapabilityUnsupported(format!(
            "Java {major} is below required minimum Java {min_version}"
        )));
    }
    Ok(major)
}
