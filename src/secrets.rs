use super::*;

/// Secretos fuera del repo: ~/.config/aurelio/secrets.conf con líneas `NOMBRE=valor`.
pub fn secrets_path() -> PathBuf {
    home_dir().unwrap_or_else(|| ".".into()).join(".config").join("aurelio").join("secrets.conf")
}

pub fn load_secrets() -> Vec<(String, String)> {
    std::fs::read_to_string(secrets_path())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// Almacén cifrado del sistema: Administrador de credenciales (entrada "aurelio:NOMBRE") o Llavero de macOS.
#[cfg(windows)]
pub fn keyring_entry(name: &str) -> Option<keyring::Entry> {
    keyring::Entry::new_with_target(&format!("aurelio:{name}"), "aurelio", name).ok()
}
#[cfg(target_os = "macos")]
pub fn keyring_entry(name: &str) -> Option<keyring::Entry> {
    keyring::Entry::new("aurelio", name).ok()
}
#[cfg(any(windows, target_os = "macos"))]
pub fn keyring_get(name: &str) -> Option<String> {
    keyring_entry(name)?.get_password().ok()
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn keyring_get(_: &str) -> Option<String> { None }

/// Mueve secrets.conf (texto plano) al almacén cifrado. Solo borra el archivo si TODOS se guardaron y se releyeron bien.
#[cfg(any(windows, target_os = "macos"))]
pub fn migrate_secrets(secrets: &[(String, String)]) -> bool {
    if secrets.is_empty() { return false; }
    let all_ok = secrets.iter().all(|(k, v)| {
        keyring_entry(k).is_some_and(|e| e.set_password(v).is_ok()) && keyring_get(k).as_deref() == Some(v.as_str())
    });
    all_ok && std::fs::remove_file(secrets_path()).is_ok()
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn migrate_secrets(_: &[(String, String)]) -> bool { false }

/// Busca un secreto: almacén del sistema, luego secrets.conf, luego variables de entorno.
pub fn lookup_secret(cfg: &ThemeConfig, name: &str) -> Option<String> {
    keyring_get(name)
        .or_else(|| cfg.secrets.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
        .or_else(|| std::env::var(name).ok())
}
