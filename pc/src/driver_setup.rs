use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Mutex;

pub const VIGEMBUS_VERSION: &str = "1.22.0";
pub const VIGEMBUS_DOWNLOAD_URL: &str =
    "https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe";
pub const VIGEMBUS_RELEASE_PAGE: &str = "https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0";
pub const VIGEMBUS_EXPECTED_SHA256: &str =
    "89220a7865076b342892f98865f3499fb7c4cfd673159e89d352c360fd014c6a";
pub const VIGEMBUS_EXPECTED_PUBLISHER: &str = "Nefarius Software Solutions e.U.";
pub const VIGEMBUS_MAINTENANCE_NOTE: &str =
    "ViGEmBus is a retired/archived upstream project. DualPad does not bundle the driver binary and never installs it automatically on startup.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriverDiagnosticStatus {
    Ready,
    Missing,
    Inaccessible,
    InitFailed,
    PermissionDenied,
    RebootRequired,
    UnsupportedPlatform,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverDiagnostic {
    pub status: DriverDiagnosticStatus,
    pub message: String,
    pub can_install: bool,
    pub version: String,
    pub download_url: String,
    pub release_page: String,
    pub expected_sha256: String,
    pub expected_publisher: String,
    pub maintenance_note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverInstallOutcome {
    pub success: bool,
    pub reboot_required: bool,
    pub verified_sha256: bool,
    pub verified_signature: bool,
    pub message: String,
}

pub trait DriverSetupBackend: Send + Sync {
    fn diagnose(&self, current_available: bool, current_reason: Option<&str>) -> DriverDiagnostic;
    fn install_with_consent(&self, consent: bool) -> Result<DriverInstallOutcome, String>;
}

pub fn classify_driver_status(available: bool, reason: Option<&str>) -> DriverDiagnosticStatus {
    if available {
        return DriverDiagnosticStatus::Ready;
    }
    if !cfg!(windows) {
        return DriverDiagnosticStatus::UnsupportedPlatform;
    }
    let lower = reason.unwrap_or("").to_ascii_lowercase();
    if lower.contains("reboot") {
        DriverDiagnosticStatus::RebootRequired
    } else if lower.contains("access denied")
        || lower.contains("permission")
        || lower.contains("error(5)")
    {
        DriverDiagnosticStatus::PermissionDenied
    } else if lower.contains("no vigembus device interface") || lower.contains("not found") {
        DriverDiagnosticStatus::Missing
    } else if lower.contains("createfilew") || lower.contains("inaccessible") {
        DriverDiagnosticStatus::Inaccessible
    } else {
        DriverDiagnosticStatus::InitFailed
    }
}

pub fn make_diagnostic(
    status: DriverDiagnosticStatus,
    message: String,
    can_install: bool,
) -> DriverDiagnostic {
    DriverDiagnostic {
        status,
        message,
        can_install,
        version: VIGEMBUS_VERSION.to_string(),
        download_url: VIGEMBUS_DOWNLOAD_URL.to_string(),
        release_page: VIGEMBUS_RELEASE_PAGE.to_string(),
        expected_sha256: VIGEMBUS_EXPECTED_SHA256.to_string(),
        expected_publisher: VIGEMBUS_EXPECTED_PUBLISHER.to_string(),
        maintenance_note: VIGEMBUS_MAINTENANCE_NOTE.to_string(),
    }
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read installer: {e}"))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected_hex) {
        return Err(format!(
            "SHA-256 mismatch: expected {expected_hex}, got {actual}"
        ));
    }
    Ok(actual)
}

pub struct UnsupportedDriverSetupBackend;

impl DriverSetupBackend for UnsupportedDriverSetupBackend {
    fn diagnose(&self, current_available: bool, current_reason: Option<&str>) -> DriverDiagnostic {
        if current_available {
            return make_diagnostic(
                DriverDiagnosticStatus::Ready,
                "ViGEmBus is ready.".to_string(),
                false,
            );
        }
        make_diagnostic(
            DriverDiagnosticStatus::UnsupportedPlatform,
            current_reason
                .unwrap_or(
                    "ViGEmBus is only supported on Windows. Keyboard Mode remains fully available.",
                )
                .to_string(),
            false,
        )
    }

    fn install_with_consent(&self, consent: bool) -> Result<DriverInstallOutcome, String> {
        if !consent {
            return Err(
                "Explicit user consent is required before installing ViGEmBus.".to_string(),
            );
        }
        Err("ViGEmBus installation is only supported on Windows hosts.".to_string())
    }
}

/// Mock backend used in automated unit and HTTP tests.
pub struct MockDriverSetupBackend {
    pub status: Mutex<DriverDiagnosticStatus>,
    pub sha_ok: bool,
    pub sig_ok: bool,
    pub reboot_needed: bool,
    pub install_calls: Mutex<u32>,
}

impl MockDriverSetupBackend {
    pub fn new(
        status: DriverDiagnosticStatus,
        sha_ok: bool,
        sig_ok: bool,
        reboot_needed: bool,
    ) -> Self {
        Self {
            status: Mutex::new(status),
            sha_ok,
            sig_ok,
            reboot_needed,
            install_calls: Mutex::new(0),
        }
    }
}

impl DriverSetupBackend for MockDriverSetupBackend {
    fn diagnose(&self, _current_available: bool, current_reason: Option<&str>) -> DriverDiagnostic {
        let st = self.status.lock().unwrap().clone();
        let can_install = matches!(
            st,
            DriverDiagnosticStatus::Missing | DriverDiagnosticStatus::InitFailed
        );
        make_diagnostic(
            st,
            current_reason
                .unwrap_or("Mock driver diagnostic")
                .to_string(),
            can_install,
        )
    }

    fn install_with_consent(&self, consent: bool) -> Result<DriverInstallOutcome, String> {
        if !consent {
            return Err(
                "Explicit user consent is required before installing ViGEmBus.".to_string(),
            );
        }
        *self.install_calls.lock().unwrap() += 1;
        if !self.sha_ok {
            return Err("SHA-256 verification failed".to_string());
        }
        if !self.sig_ok {
            return Err("Authenticode publisher verification failed".to_string());
        }
        if self.reboot_needed {
            *self.status.lock().unwrap() = DriverDiagnosticStatus::RebootRequired;
        } else {
            *self.status.lock().unwrap() = DriverDiagnosticStatus::Ready;
        }
        Ok(DriverInstallOutcome {
            success: true,
            reboot_required: self.reboot_needed,
            verified_sha256: true,
            verified_signature: true,
            message: if self.reboot_needed {
                "ViGEmBus installed (reboot required to activate driver).".to_string()
            } else {
                "ViGEmBus verified and installed.".to_string()
            },
        })
    }
}

#[cfg(windows)]
pub struct WinDriverSetupBackend;

#[cfg(windows)]
impl DriverSetupBackend for WinDriverSetupBackend {
    fn diagnose(&self, current_available: bool, current_reason: Option<&str>) -> DriverDiagnostic {
        let st = classify_driver_status(current_available, current_reason);
        let msg = match st {
            DriverDiagnosticStatus::Ready => {
                "ViGEmBus is installed and ready for Xbox 360 and DualShock 4 emulation.".to_string()
            }
            DriverDiagnosticStatus::Missing => {
                "ViGEmBus driver interface was not found on this PC. Install ViGEmBus to enable virtual controllers, or continue in Keyboard Mode.".to_string()
            }
            DriverDiagnosticStatus::PermissionDenied => {
                "Access to ViGEmBus was denied. Check security software or driver permissions.".to_string()
            }
            DriverDiagnosticStatus::Inaccessible => {
                "ViGEmBus interface exists but could not be opened. Try restarting or repairing the driver.".to_string()
            }
            DriverDiagnosticStatus::RebootRequired => {
                "A Windows reboot is required to finish activating ViGEmBus.".to_string()
            }
            _ => current_reason
                .unwrap_or("ViGEmBus initialization failed.")
                .to_string(),
        };
        let can_install = matches!(
            st,
            DriverDiagnosticStatus::Missing
                | DriverDiagnosticStatus::Inaccessible
                | DriverDiagnosticStatus::InitFailed
        );
        make_diagnostic(st, msg, can_install)
    }

    fn install_with_consent(&self, consent: bool) -> Result<DriverInstallOutcome, String> {
        use std::process::Command;

        if !consent {
            return Err(
                "Explicit user consent is required before installing ViGEmBus.".to_string(),
            );
        }

        let tmp_dir = std::env::temp_dir().join(format!(
            "dualpad-vigem-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp_dir)
            .map_err(|e| format!("Failed to create temporary download directory: {e}"))?;
        let installer_path = tmp_dir.join("ViGEmBus_1.22.0_x64_x86_arm64.exe");

        let cleanup = || {
            let _ = std::fs::remove_file(&installer_path);
            let _ = std::fs::remove_dir(&tmp_dir);
        };

        // Download official installer over TLS 1.2 without modifying system settings.
        let dl_script = format!(
            "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
             Invoke-WebRequest -UseBasicParsing -Uri '{}' -OutFile '{}'",
            VIGEMBUS_DOWNLOAD_URL,
            installer_path.display().to_string().replace('\'', "''")
        );
        let dl = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &dl_script])
            .output()
            .map_err(|e| {
                cleanup();
                format!("Failed to start PowerShell download: {e}")
            })?;
        if !dl.status.success() || !installer_path.is_file() {
            let err = String::from_utf8_lossy(&dl.stderr).trim().to_string();
            cleanup();
            return Err(format!("Official ViGEmBus download failed: {err}"));
        }

        // 1. Verify SHA-256 strictly in Rust before launching anything.
        if let Err(e) = verify_file_sha256(&installer_path, VIGEMBUS_EXPECTED_SHA256) {
            cleanup();
            return Err(format!("Integrity check refused installer: {e}"));
        }

        // 2. Verify Authenticode signature & expected publisher.
        let sig_script = format!(
            "$s = Get-AuthenticodeSignature -LiteralPath '{}'; \
             if ($s.Status -ne 'Valid') {{ exit 2 }}; \
             $subj = [string]$s.SignerCertificate.Subject; \
             if ($subj -notlike '*{}*') {{ Write-Output $subj; exit 3 }}; \
             Write-Output $subj",
            installer_path.display().to_string().replace('\'', "''"),
            VIGEMBUS_EXPECTED_PUBLISHER
        );
        let sig = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &sig_script])
            .output()
            .map_err(|e| {
                cleanup();
                format!("Failed to verify Authenticode signature: {e}")
            })?;
        if !sig.status.success() {
            let code = sig.status.code().unwrap_or(-1);
            cleanup();
            return Err(format!(
                "Authenticode verification rejected installer (exit code {code}; expected valid signature from {VIGEMBUS_EXPECTED_PUBLISHER})."
            ));
        }

        // 3. Launch installer elevated only with explicit user consent and wait for exit code.
        let run_script = format!(
            "$p = Start-Process -FilePath '{}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
            installer_path.display().to_string().replace('\'', "''")
        );
        let run = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &run_script])
            .output()
            .map_err(|e| {
                cleanup();
                format!("Failed to launch ViGEmBus installer: {e}")
            })?;
        let exit_code = run.status.code().unwrap_or(-1);
        cleanup();

        match exit_code {
            0 => Ok(DriverInstallOutcome {
                success: true,
                reboot_required: false,
                verified_sha256: true,
                verified_signature: true,
                message: "ViGEmBus v1.22.0 installer completed. Click Retry Detection to activate virtual controllers.".to_string(),
            }),
            3010 => Ok(DriverInstallOutcome {
                success: true,
                reboot_required: true,
                verified_sha256: true,
                verified_signature: true,
                message: "ViGEmBus v1.22.0 installed. Windows requested a reboot (code 3010) to finish activating the driver.".to_string(),
            }),
            1602 | 1223 => Err("ViGEmBus installation was canceled by the user.".to_string()),
            other => Err(format!("ViGEmBus installer exited with code {other}.")),
        }
    }
}

pub fn create_default_driver_setup() -> std::sync::Arc<dyn DriverSetupBackend> {
    #[cfg(windows)]
    {
        std::sync::Arc::new(WinDriverSetupBackend)
    }
    #[cfg(not(windows))]
    {
        std::sync::Arc::new(UnsupportedDriverSetupBackend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_consent_and_validates_sha_and_signature() {
        let m = MockDriverSetupBackend::new(DriverDiagnosticStatus::Missing, true, true, false);
        assert!(m.install_with_consent(false).is_err());
        assert_eq!(*m.install_calls.lock().unwrap(), 0);

        let ok = m.install_with_consent(true).unwrap();
        assert!(ok.success && ok.verified_sha256 && ok.verified_signature && !ok.reboot_required);

        let bad_sha =
            MockDriverSetupBackend::new(DriverDiagnosticStatus::Missing, false, true, false);
        assert!(bad_sha.install_with_consent(true).is_err());

        let bad_sig =
            MockDriverSetupBackend::new(DriverDiagnosticStatus::Missing, true, false, false);
        assert!(bad_sig.install_with_consent(true).is_err());

        let reboot = MockDriverSetupBackend::new(DriverDiagnosticStatus::Missing, true, true, true);
        assert!(reboot.install_with_consent(true).unwrap().reboot_required);
    }

    #[test]
    fn verify_sha256_helper_checks_digest() {
        let p = std::env::temp_dir().join("dualpad-sha-test.bin");
        std::fs::write(&p, b"dualpad-verify-test").unwrap();
        let expected = hex::encode(Sha256::digest(b"dualpad-verify-test"));
        assert!(verify_file_sha256(&p, &expected).is_ok());
        assert!(verify_file_sha256(&p, &"0".repeat(64)).is_err());
        let _ = std::fs::remove_file(&p);
    }
}
