use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// Registers Peal to start at login, but only for an installed copy: a build
/// run from `build/` would otherwise register that path instead.
pub fn register_if_installed() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let installed = exe.starts_with("/Applications")
        || std::env::var_os("HOME").is_some_and(|home| {
            exe.starts_with(format!("{}/Applications", home.to_string_lossy()))
        });
    if !installed {
        return;
    }
    let service = unsafe { SMAppService::mainAppService() };
    if unsafe { service.status() } == SMAppServiceStatus::Enabled {
        return;
    }
    if let Err(err) = unsafe { service.registerAndReturnError() } {
        eprintln!(
            "peal-agent: not added as a login item: {}",
            err.localizedDescription()
        );
    }
}
