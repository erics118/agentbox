use anyhow::Context;
use serde::Deserialize;
use std::path::Path;
use std::process::Command;

use crate::agents::AgentProfile;

const TERMINAL_ENV_PASSTHROUGH: &[&str] = &[
    "TERM",
    "COLORTERM",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "NO_COLOR",
    "FORCE_COLOR",
    "CLICOLOR",
];

#[derive(Debug, Deserialize)]
struct MachineSummary {
    name: String,
    state: String,
}

/// OCI registry hostnames needed to pull the base image.
pub fn registry_hosts_for_image(image: &str) -> Vec<String> {
    let registry = image
        .split_once('/')
        .map(|(first, _)| first)
        .filter(|first| first.contains('.') || first.contains(':') || *first == "localhost");
    match registry {
        None => [
            "docker.io",
            "index.docker.io",
            "registry-1.docker.io",
            "auth.docker.io",
            "production.cloudfront.docker.com",
        ]
        .iter()
        .map(|host| host.to_string())
        .collect(),
        Some("ghcr.io") => vec![
            "ghcr.io".to_string(),
            "pkg-containers.githubusercontent.com".to_string(),
        ],
        Some(host) => vec![host.to_string()],
    }
}

fn effective_allow_hosts(profile: &AgentProfile) -> Vec<String> {
    let mut hosts = profile.allow_hosts.clone();
    hosts.extend(registry_hosts_for_image(&profile.base_image));
    hosts.sort();
    hosts.dedup();
    hosts
}

fn stable_hash(parts: &[&str]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for part in parts {
        for byte in (part.len() as u64)
            .to_le_bytes()
            .iter()
            .chain(part.as_bytes())
        {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

fn sanitized_component(value: &str) -> String {
    let sanitized: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('-');
    let non_empty = if trimmed.is_empty() { "item" } else { trimmed };
    non_empty.chars().take(20).collect()
}

fn machine_prefix(agent_name: &str, project_dir: &Path) -> String {
    let basename = project_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project");
    let project = project_dir.to_string_lossy();
    let project_hash = stable_hash(&["agentbox-project-v1", agent_name, &project]);
    format!(
        "agentbox-{}-{}-{project_hash:016x}",
        sanitized_component(agent_name),
        sanitized_component(basename)
    )
}

fn machine_name_for_project(
    agent_name: &str,
    project_dir: &Path,
    profile: &AgentProfile,
) -> anyhow::Result<String> {
    let hosts = effective_allow_hosts(profile);
    let policy = serde_json::to_string(&serde_json::json!({
        "version": 1,
        "image": profile.base_image,
        "binary": profile.binary,
        "args": profile.args,
        "env": profile.env,
        "allow_hosts": hosts,
    }))?;
    let policy_hash = stable_hash(&["agentbox-policy-v1", &policy]);
    Ok(format!(
        "{}-{policy_hash:016x}",
        machine_prefix(agent_name, project_dir)
    ))
}

fn ensure_smolvm() -> anyhow::Result<()> {
    let output = Command::new("smolvm")
        .arg("--version")
        .output()
        .context("smolvm CLI not found on PATH")?;
    if output.status.success() {
        Ok(())
    } else {
        anyhow::bail!(
            "`smolvm --version` failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )
    }
}

fn canonical_project(project_dir: &Path) -> anyhow::Result<std::path::PathBuf> {
    std::fs::canonicalize(project_dir)
        .context(format!("resolving project {}", project_dir.display()))
}

fn run_checked(command: &mut Command, context: &str) -> anyhow::Result<()> {
    let status = command
        .status()
        .context(format!("running `smolvm {context}`"))?;
    if status.success() {
        Ok(())
    } else {
        anyhow::bail!("`smolvm {context}` failed ({status})")
    }
}

fn list_machines() -> anyhow::Result<Vec<MachineSummary>> {
    let output = Command::new("smolvm")
        .args(["machine", "ls", "--json"])
        .output()
        .context("running `smolvm machine ls`")?;
    if !output.status.success() {
        anyhow::bail!(
            "`smolvm machine ls` failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    serde_json::from_slice(&output.stdout).context("parsing `smolvm machine ls --json`")
}

fn machine_variants(agent_name: &str, project_dir: &Path) -> anyhow::Result<Vec<MachineSummary>> {
    let prefix = format!("{}-", machine_prefix(agent_name, project_dir));
    Ok(list_machines()?
        .into_iter()
        .filter(|machine| machine.name.starts_with(&prefix))
        .collect())
}

fn create_machine(machine: &str, profile: &AgentProfile, project_dir: &Path) -> anyhow::Result<()> {
    let mut command = Command::new("smolvm");
    command.args([
        "machine",
        "create",
        "--name",
        machine,
        "--image",
        &profile.base_image,
        "--net",
    ]);
    for host in effective_allow_hosts(profile) {
        command.args(["--allow-host", &host]);
    }
    command.args([
        "--volume",
        &format!("{}:/workspace", project_dir.display()),
        "--workdir",
        "/workspace",
    ]);
    run_checked(&mut command, "machine create")?;
    run_checked(
        Command::new("smolvm").args(["machine", "start", "--name", machine]),
        "machine start",
    )
}

fn ensure_machine_running(
    agent_name: &str,
    machine: &str,
    profile: &AgentProfile,
    project_dir: &Path,
) -> anyhow::Result<()> {
    let variants = machine_variants(agent_name, project_dir)?;
    if let Some(current) = variants.iter().find(|candidate| candidate.name == machine) {
        if current.state != "running" {
            run_checked(
                Command::new("smolvm").args(["machine", "start", "--name", machine]),
                "machine start",
            )?;
        }
        return Ok(());
    }

    if !variants.is_empty() {
        let names = variants
            .iter()
            .map(|variant| variant.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!(
            "sandbox policy or image changed; existing machine(s): {names}. \
             Run `agentbox recreate {agent_name} --project {} --force` to apply the new policy \
             (this deletes sandbox-local auth and state)",
            project_dir.display()
        );
    }

    create_machine(machine, profile, project_dir)
}

fn prepare_machine(agent_name: &str, project_dir: &Path) -> anyhow::Result<(AgentProfile, String)> {
    ensure_smolvm()?;
    let profile = crate::agents::load_profile(agent_name)?;
    let project_dir = canonical_project(project_dir)?;
    if !project_dir.is_dir() {
        anyhow::bail!("project path is not a directory: {}", project_dir.display());
    }

    let machine = machine_name_for_project(agent_name, &project_dir, &profile)?;
    ensure_machine_running(agent_name, &machine, &profile, &project_dir)?;
    Ok((profile, machine))
}

fn add_terminal_env(command: &mut Command) {
    for variable in TERMINAL_ENV_PASSTHROUGH {
        if let Some(value) = std::env::var_os(variable) {
            command.args(["--env", &format!("{variable}={}", value.to_string_lossy())]);
        }
    }
}

pub fn run_agent(agent_name: &str, project_dir: &Path, args: &[String]) -> anyhow::Result<()> {
    let (profile, machine) = prepare_machine(agent_name, project_dir)?;
    let mut command = Command::new("smolvm");
    command.args(["machine", "exec", "--name", &machine, "-it"]);
    add_terminal_env(&mut command);
    for (key, value) in &profile.env {
        command.args(["--env", &format!("{key}={value}")]);
    }
    command.arg("--").arg(&profile.binary);
    command.args(&profile.args).args(args);

    let status = command.status().context("running `smolvm machine exec`")?;
    if !status.success() {
        anyhow::bail!("{} exited ({status})", profile.binary);
    }
    Ok(())
}

pub fn shell(agent_name: &str, project_dir: &Path) -> anyhow::Result<()> {
    let (_, machine) = prepare_machine(agent_name, project_dir)?;
    let mut command = Command::new("smolvm");
    command.args(["machine", "exec", "--name", &machine, "-it"]);
    add_terminal_env(&mut command);
    command.args(["--", "/bin/bash"]);
    run_checked(&mut command, "machine exec")
}

pub fn stop(agent_name: &str, project_dir: &Path) -> anyhow::Result<()> {
    ensure_smolvm()?;
    let project_dir = canonical_project(project_dir)?;
    let variants = machine_variants(agent_name, &project_dir)?;
    if variants.is_empty() {
        println!("no machine for this project (nothing to stop)");
        return Ok(());
    }
    for machine in variants {
        if machine.state == "running" {
            run_checked(
                Command::new("smolvm").args(["machine", "stop", "--name", &machine.name]),
                "machine stop",
            )?;
            println!("stopped {}", machine.name);
        }
    }
    Ok(())
}

fn delete_machines(agent_name: &str, project_dir: &Path, force: bool) -> anyhow::Result<usize> {
    let variants = machine_variants(agent_name, project_dir)?;
    if variants.is_empty() {
        return Ok(0);
    }
    if !force {
        anyhow::bail!(
            "refusing to delete persistent sandbox state without --force; \
             rerun with `--force` after confirming sandbox-local auth may be lost"
        );
    }
    for machine in &variants {
        run_checked(
            Command::new("smolvm").args(["machine", "delete", "--name", &machine.name, "--force"]),
            "machine delete",
        )?;
        println!("deleted {}", machine.name);
    }
    Ok(variants.len())
}

pub fn delete(agent_name: &str, project_dir: &Path, force: bool) -> anyhow::Result<()> {
    ensure_smolvm()?;
    let project_dir = canonical_project(project_dir)?;
    if delete_machines(agent_name, &project_dir, force)? == 0 {
        println!("no machine for this project (nothing to delete)");
    }
    Ok(())
}

pub fn recreate(agent_name: &str, project_dir: &Path, force: bool) -> anyhow::Result<()> {
    ensure_smolvm()?;
    let profile = crate::agents::load_profile(agent_name)?;
    let project_dir = canonical_project(project_dir)?;
    delete_machines(agent_name, &project_dir, force)?;
    let machine = machine_name_for_project(agent_name, &project_dir, &profile)?;
    create_machine(&machine, &profile, &project_dir)?;
    println!("recreated {machine}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn registry_hosts_for_ghcr_image_has_ghcr() {
        let hosts = registry_hosts_for_image("ghcr.io/example/image@sha256:abc");
        assert!(hosts.contains(&"ghcr.io".to_string()));
        assert!(hosts.contains(&"pkg-containers.githubusercontent.com".to_string()));
    }

    #[test]
    fn registry_hosts_for_docker_hub_short_name_uses_docker_hub() {
        let hosts = registry_hosts_for_image("alpine:latest");
        assert!(hosts.contains(&"registry-1.docker.io".to_string()));
    }

    #[test]
    fn machine_name_is_stable_and_policy_sensitive() {
        let project = Path::new("/Users/eric/dev/front");
        let profile = profile();
        let first = machine_name_for_project("claude", project, &profile).unwrap();
        let second = machine_name_for_project("claude", project, &profile).unwrap();
        let mut changed = profile;
        changed.allow_hosts.push("example.com".into());
        let changed = machine_name_for_project("claude", project, &changed).unwrap();

        assert_eq!(first, second);
        assert_ne!(first, changed);
        assert!(first.starts_with("agentbox-claude-front-"));
    }

    #[test]
    fn machine_name_sanitizes_agent_names() {
        let name =
            machine_name_for_project("../../Agent Name", Path::new("/tmp/project"), &profile())
                .unwrap();
        assert!(!name.contains('/'));
        assert!(!name.contains(' '));
    }

    fn profile() -> AgentProfile {
        AgentProfile {
            binary: "claude".into(),
            args: vec!["--dangerously-skip-permissions".into()],
            base_image: "ghcr.io/example/image@sha256:abc".into(),
            env: BTreeMap::new(),
            allow_hosts: vec!["api.example.com".into()],
        }
    }
}
