use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AgentProfile {
    pub binary: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub base_image: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub allow_hosts: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AgentProfileOverride {
    pub binary: Option<String>,
    pub args: Option<Vec<String>>,
    pub base_image: Option<String>,
    pub env: Option<BTreeMap<String, String>>,
    pub allow_hosts: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct AgentsToml {
    agent: BTreeMap<String, AgentProfile>,
}

#[derive(Debug, Deserialize)]
struct UserAgentsToml {
    agent: BTreeMap<String, toml::Table>,
}

fn apply_override(profile: &mut AgentProfile, override_: AgentProfileOverride) {
    if let Some(value) = override_.binary {
        profile.binary = value;
    }
    if let Some(value) = override_.args {
        profile.args = value;
    }
    if let Some(value) = override_.base_image {
        profile.base_image = value;
    }
    if let Some(value) = override_.env {
        profile.env = value;
    }
    if let Some(value) = override_.allow_hosts {
        profile.allow_hosts = value;
    }
}

fn validate_profile(name: &str, profile: &mut AgentProfile) -> anyhow::Result<()> {
    if profile.binary.trim().is_empty() {
        anyhow::bail!("agent profile '{name}' has an empty binary");
    }
    if profile.base_image.trim().is_empty() {
        anyhow::bail!("agent profile '{name}' has an empty base_image");
    }
    if profile
        .env
        .keys()
        .any(|key| key.is_empty() || key.contains('='))
    {
        anyhow::bail!("agent profile '{name}' contains an invalid environment variable name");
    }
    if profile
        .allow_hosts
        .iter()
        .any(|host| host.trim().is_empty())
    {
        anyhow::bail!("agent profile '{name}' contains an empty allow_hosts entry");
    }

    profile.allow_hosts.sort();
    profile.allow_hosts.dedup();
    Ok(())
}

/// Merge a user table on top of the built-in defaults
/// Existing built-in agents can be overridden per-key; brand-new user-defined
/// agents must provide a complete profile
pub fn merge_agent_tables(
    mut base: BTreeMap<String, AgentProfile>,
    overrides: BTreeMap<String, toml::Table>,
) -> anyhow::Result<BTreeMap<String, AgentProfile>> {
    for (name, table) in overrides {
        if let Some(existing) = base.get_mut(&name) {
            let override_: AgentProfileOverride = table.try_into()?;
            apply_override(existing, override_);
        } else {
            let profile: AgentProfile = table.try_into()?;
            base.insert(name, profile);
        }
    }
    for (name, profile) in &mut base {
        validate_profile(name, profile)?;
    }
    Ok(base)
}

fn load_profiles() -> anyhow::Result<BTreeMap<String, AgentProfile>> {
    let builtin: AgentsToml = toml::from_str(include_str!("../agents.toml"))?;
    let mut profiles = builtin.agent;
    if let Some(user_path) = user_agents_path() {
        match std::fs::read_to_string(&user_path) {
            Ok(text) => {
                if !text.trim().is_empty() {
                    let user: UserAgentsToml = toml::from_str(&text)
                        .context(format!("parsing {}", user_path.display()))?;
                    profiles = merge_agent_tables(profiles, user.agent)
                        .context(format!("parsing {}", user_path.display()))?;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).context(format!("reading {}", user_path.display()));
            }
        }
    }
    Ok(profiles)
}

fn user_agents_path() -> Option<PathBuf> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".config")));

    Some(config_dir?.join("agentbox/agents.toml"))
}

/// Look up a single agent profile by name
pub fn load_profile(name: &str) -> anyhow::Result<AgentProfile> {
    load_profiles()?
        .remove(name)
        .ok_or_else(|| anyhow::anyhow!("no agent profile named '{name}' in agents.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn merge_overrides_existing_and_adds_new() {
        let mut base = BTreeMap::new();
        base.insert("a".to_string(), profile("bin-a"));
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "a".to_string(),
            toml::toml! {
                binary = "bin-a2"
            },
        );
        overrides.insert(
            "b".to_string(),
            toml::toml! {
                binary = "bin-b"
                base_image = "example/image@sha256:abc"
            },
        );

        let merged = merge_agent_tables(base, overrides).unwrap();
        assert_eq!(merged["a"].binary, "bin-a2");
        assert_eq!(merged["b"].binary, "bin-b");
    }

    #[test]
    fn unknown_profile_fields_are_rejected() {
        let mut base = BTreeMap::new();
        base.insert("a".to_string(), profile("bin-a"));
        let overrides = BTreeMap::from([(
            "a".to_string(),
            toml::toml! {
                install = "curl | sh"
            },
        )]);

        assert!(merge_agent_tables(base, overrides).is_err());
    }

    #[test]
    fn allow_hosts_are_canonicalized() {
        let mut base = BTreeMap::new();
        let mut profile = profile("bin-a");
        profile.allow_hosts = vec!["b.example".into(), "a.example".into(), "b.example".into()];
        base.insert("a".to_string(), profile);

        let merged = merge_agent_tables(base, BTreeMap::new()).unwrap();
        assert_eq!(
            merged["a"].allow_hosts,
            vec!["a.example".to_string(), "b.example".to_string()]
        );
    }

    #[test]
    fn config_read_errors_are_not_ignored() {
        let _lock = env_lock();
        let xdg = tempfile::tempdir().unwrap();
        let config_path = xdg.path().join("agentbox/agents.toml");
        std::fs::create_dir_all(&config_path).unwrap();
        let _guard = EnvGuard::set_path("XDG_CONFIG_HOME", xdg.path());

        let error = load_profile("claude").unwrap_err().to_string();
        assert!(error.contains("reading"));
        assert!(error.contains("agents.toml"));
    }

    #[test]
    fn load_builtin_claude() {
        let _lock = env_lock();
        let xdg = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::set_path("XDG_CONFIG_HOME", xdg.path());
        let profile = load_profile("claude").unwrap();
        assert_eq!(profile.binary, "claude");
        assert!(profile.base_image.contains("@sha256:"));
        assert_eq!(profile.args, ["--dangerously-skip-permissions"]);
    }

    #[test]
    fn load_builtin_codex() {
        let _lock = env_lock();
        let xdg = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::set_path("XDG_CONFIG_HOME", xdg.path());
        let profile = load_profile("codex").unwrap();
        assert_eq!(profile.binary, "codex");
        assert!(profile.base_image.contains("@sha256:"));
        assert_eq!(profile.args, ["--dangerously-bypass-approvals-and-sandbox"]);
    }

    #[test]
    fn unknown_agent_errors() {
        let _lock = env_lock();
        let xdg = tempfile::tempdir().unwrap();
        let _guard = EnvGuard::set_path("XDG_CONFIG_HOME", xdg.path());
        assert!(load_profile("nope").is_err());
    }

    fn profile(binary: &str) -> AgentProfile {
        AgentProfile {
            binary: binary.to_string(),
            args: vec![],
            base_image: "example/image@sha256:abc".to_string(),
            env: BTreeMap::new(),
            allow_hosts: vec![],
        }
    }

    fn env_lock() -> MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    struct EnvGuard {
        key: &'static str,
        old: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set_path(key: &'static str, value: &std::path::Path) -> Self {
            let old = std::env::var_os(key);
            std::env::set_var(key, value);
            Self { key, old }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.old {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }
}
