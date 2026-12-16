/// Nombres `${VAR}` que usa un comando.
pub fn env_refs(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = cmd;
    while let Some(i) = rest.find("${") {
        let Some(j) = rest[i + 2..].find('}') else { break };
        out.push(rest[i + 2..i + 2 + j].to_string());
        rest = &rest[i + 3 + j..];
    }
    out
}

/// Comilla un argumento para el shell, de forma que se pase literal (nombres de colecciones ajenas).
pub fn shell_quote(s: &str, shell: &str) -> String {
    let sh = shell.to_lowercase();
    if sh.contains("powershell") || sh.contains("pwsh") {
        // PowerShell también cierra la cadena con las comillas tipográficas “ ” „
        let mut out = String::from("\"");
        for c in s.chars() {
            if matches!(c, '`' | '"' | '$' | '\u{201C}' | '\u{201D}' | '\u{201E}') { out.push('`'); }
            out.push(c);
        }
        out + "\""
    } else if sh.contains("cmd") {
        format!("\"{}\"", s.replace(['"', '%'], "")) // cmd no tiene escape fiable para " ni %
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// rainfrog con la contraseña por PGPASSWORD (la lee sqlx) en vez de dentro de la URL:
/// así no aparece en la lista de procesos ni en los logs de auditoría (EDR) que guardan líneas de comando.
pub fn db_command(url: &str, shell: &str) -> String {
    let parsed = url.split_once("://").and_then(|(scheme, rest)| {
        let (userinfo, host) = rest.split_once('@')?;
        let (user, pass) = userinfo.split_once(':')?;
        let var = pass.strip_prefix("${")?.strip_suffix('}')?;
        Some((format!("{scheme}://{user}@{host}"), var))
    });
    let Some((clean, var)) = parsed else { return format!("rainfrog --url \"{url}\"") };
    let sh = shell.to_lowercase();
    if sh.contains("powershell") || sh.contains("pwsh") {
        format!("$env:PGPASSWORD=\"${{{var}}}\"; rainfrog --url \"{clean}\"")
    } else if sh.contains("cmd") {
        format!("set \"PGPASSWORD=${{{var}}}\" && rainfrog --url \"{clean}\"")
    } else {
        format!("PGPASSWORD=\"${{{var}}}\" rainfrog --url \"{clean}\"")
    }
}

/// `${VAR}` -> referencia de variable del shell, así el valor nunca se escribe en la línea ni en el historial.
pub fn shell_env_refs(cmd: &str, shell: &str) -> String {
    let sh = shell.to_lowercase();
    let (pre, post) = if sh.contains("powershell") || sh.contains("pwsh") {
        ("${env:", "}")
    } else if sh.contains("cmd") {
        ("%", "%")
    } else {
        return cmd.to_string(); // bash/sh ya entienden ${VAR}
    };
    let mut out = String::new();
    let mut rest = cmd;
    while let Some(i) = rest.find("${") {
        let Some(j) = rest[i + 2..].find('}') else { break };
        out.push_str(&rest[..i]);
        out.push_str(pre);
        out.push_str(&rest[i + 2..i + 2 + j]);
        out.push_str(post);
        rest = &rest[i + 3 + j..];
    }
    out.push_str(rest);
    out
}
