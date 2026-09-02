//! crates/adapterctl/src/platform/mod.rs — shared contract of the platform
//! layer: trait `PlatformServiceManager`, `PlatformError`, `ServiceContext`,
//! `StorageChoice` and the `platform_manager()` factory. Types that in the drafts
//! were scattered across several files are gathered here in one place.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

use std::path::Path;

/// Storage backend choice made by the install-flow. Defined here
/// (platform-independent choice), not in managed_docker — this is not about Docker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageChoice {
    Sqlite,
    ExistingPostgres,
    ManagedDockerPostgres,
    ExternalManagedPostgres,
}

/// Platform-specific outcome — single error type for all
/// service-manager layer operations (useradd/sc.exe/systemctl/chown/icacls).
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("command failed: {0}")]
    CommandFailed(String),
    #[allow(dead_code)]
    #[error("unsupported on this platform: {0}")]
    Unsupported(String),
}

/// Context required by the platform layer to register the service.
#[derive(Debug)]
pub struct ServiceContext<'a> {
    #[allow(dead_code)]
    pub binary_path: &'a Path,
    #[allow(dead_code)]
    pub config_path: &'a Path,
    #[allow(dead_code)]
    pub env_file_path: &'a Path,
    /// install-prefix (/opt/agent-connector), where files are copied to.
    /// Read by the systemd and launchd layers; the Windows service manager has no
    /// notion of a working directory, so the field is intentionally unused there.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub working_directory: &'a Path,
    #[allow(dead_code)]
    pub data_directory: &'a Path,
    /// Service account the unit runs as. systemd and launchd both consume it;
    /// Windows runs under the `NT SERVICE\adapterd` virtual account instead.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub user: &'a str,
}

/// Unified service-management contract for all platforms.
pub trait PlatformServiceManager: Send + Sync {
    /// Creates the system user for the service if it does not exist.
    fn ensure_service_user(&self, name: &str) -> Result<(), PlatformError>;
    /// Registers the service (systemd unit / sc.exe) with autostart.
    fn register_service(&self, ctx: &ServiceContext) -> Result<(), PlatformError>;
    /// Removes the service. Idempotent for an already-stopped one.
    fn unregister_service(&self, name: &str) -> Result<(), PlatformError>;
    /// Starts the service.
    fn start_service(&self, name: &str) -> Result<(), PlatformError>;
    /// Stops the service, NOT removing its registration. Idempotent for
    /// an already-stopped one — stopping a nonexistent service is not an error.
    fn stop_service(&self, name: &str) -> Result<(), PlatformError>;
    /// Restarts the service (stop + start). Platform-optimal path:
    /// Linux — systemctl restart, macOS — kickstart -k (already kill+start),
    /// Windows — sc stop (ignore) + sc start.
    fn restart_service(&self, name: &str) -> Result<(), PlatformError>;
    /// Restricts file permissions (chmod 0600+chown / icacls readonly).
    fn restrict_file_permissions(&self, path: &Path, owner: &str) -> Result<(), PlatformError>;
}

/// Selects the `PlatformServiceManager` implementation for the current OS.
pub fn platform_manager() -> Result<Box<dyn PlatformServiceManager>, PlatformError> {
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WindowsService))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(linux::Systemd))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::Launchd))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Err(PlatformError::Unsupported(
            "this operating system is not supported by adapterctl".into(),
        ))
    }
}

/// Generator of a sufficiently long (>= 32 characters) password for managed-docker
/// Postgres. Never returns a short static default — rule #4.
pub fn generate_secure_password() -> String {
    use rand::Rng;
    const CHARS: &[u8] =
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*-_=+";
    let mut rng = rand::rng();
    (0..40)
        .map(|_| {
            let idx = rng.random_range(0..CHARS.len());
            CHARS[idx] as char
        })
        .collect()
}
