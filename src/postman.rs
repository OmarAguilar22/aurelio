//! Colecciones Postman v2.1 (.json) ejecutadas con newman, el runner oficial de Postman:
//! scripts de pre-request, tests y `pm.*` funcionan igual que en la app.
use serde_json::Value;
use std::path::Path;

pub struct Entry {
    /// "Carpeta / Petición" para mostrar
    pub label: String,
    /// nombre del item tal cual, lo que recibe `newman --folder`; None = toda la colección
    pub folder: Option<String>,
    pub detail: String,
}

/// Lista colección completa, carpetas y peticiones.
pub fn load(collection: &Path) -> Result<Vec<Entry>, String> {
    let coll = read_json(collection)?;
    let name = coll["info"]["name"].as_str().unwrap_or("colección");
    let mut out = vec![Entry { label: format!("[{}] completa", name), folder: None, detail: "todas las peticiones en orden".into() }];
    walk(&coll["item"], "", &mut out);
    Ok(out)
}

fn walk(items: &Value, prefix: &str, out: &mut Vec<Entry>) {
    for item in items.as_array().into_iter().flatten() {
        let name = item["name"].as_str().unwrap_or("(sin nombre)");
        let label = format!("{}{}", prefix, name);
        if item["item"].is_array() {
            out.push(Entry { label: format!("{}/", label), folder: Some(name.into()), detail: "carpeta".into() });
            walk(&item["item"], &format!("{} / ", label), out);
        } else {
            let req = &item["request"];
            let (method, url) = match req {
                Value::String(u) => ("GET", u.as_str()), // v2.1 permite que `request` sea solo la URL
                _ => (req["method"].as_str().unwrap_or("GET"), req["url"].as_str().or(req["url"]["raw"].as_str()).unwrap_or("")),
            };
            out.push(Entry { label, folder: Some(name.into()), detail: format!("{} {}", method.to_uppercase(), url) });
        }
    }
}

/// Secretos que se inyectan con `--env-var`: solo las claves que TU environment declara vacías.
/// No se buscan `{{...}}` en la colección: una colección ajena podría pedir `{{CUALQUIER_PASS}}`
/// y mandarla a otro servidor con `pm.sendRequest`.
pub fn secret_names(environment: Option<&Path>) -> Result<Vec<String>, String> {
    let Some(env) = environment else { return Ok(Vec::new()) };
    let (mut defined, mut empty) = (Vec::new(), Vec::new());
    collect_defined(&read_json(env)?["values"], &mut defined, &mut empty);
    empty.retain(|n| !n.is_empty() && !defined.contains(n) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    empty.sort();
    empty.dedup();
    Ok(empty)
}

fn collect_defined(vars: &Value, defined: &mut Vec<String>, empty: &mut Vec<String>) {
    for v in vars.as_array().into_iter().flatten() {
        let Some(k) = v["key"].as_str() else { continue };
        let has_value = v["enabled"].as_bool() != Some(false) && !matches!(&v["value"], Value::Null) && v["value"] != "";
        if has_value { defined.push(k.into()) } else { empty.push(k.into()) }
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {}", path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lista_y_secretos() {
        let dir = std::env::temp_dir().join("aurelio_postman_test");
        std::fs::create_dir_all(&dir).unwrap();
        let coll = dir.join("c.json");
        let env = dir.join("e.json");
        std::fs::write(&coll, r#"{
            "info": {"name": "Mi API"},
            "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{TOKEN}}"}]},
            "variable": [{"key": "host", "value": "http://coll"}],
            "item": [{"name": "Usuarios", "item": [{"name": "Crear", "request": {"method": "post", "url": {"raw": "{{host}}/users"}}}]},
                     {"name": "Ping", "request": "{{host}}/ping"}]
        }"#).unwrap();
        std::fs::write(&env, r#"{"values": [{"key": "username", "value": "ana"}, {"key": "API_KEY", "value": ""}]}"#).unwrap();

        let e = load(&coll).unwrap();
        let labels: Vec<_> = e.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, ["[Mi API] completa", "Usuarios/", "Usuarios / Crear", "Ping"]);
        assert_eq!(e[0].folder, None);
        assert_eq!(e[2].folder.as_deref(), Some("Crear"));
        assert_eq!(e[2].detail, "POST {{host}}/users");
        assert_eq!(e[3].detail, "GET {{host}}/ping");
        // TOKEN lo pide la colección pero el environment no lo declara: no se entrega
        assert_eq!(secret_names(Some(&env)).unwrap(), ["API_KEY"]);
        assert!(secret_names(None).unwrap().is_empty());
    }

    #[test]
    fn shell_refs() {
        assert_eq!(crate::shell_env_refs("a ${P}@h ${Q}", "powershell.exe"), "a ${env:P}@h ${env:Q}");
        assert_eq!(crate::shell_env_refs("a ${P}@h", "cmd.exe"), "a %P%@h");
        assert_eq!(crate::shell_env_refs("a ${P", "pwsh"), "a ${P");
    }
}
