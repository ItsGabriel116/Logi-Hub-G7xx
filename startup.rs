//! Conserto da inicialização com o Windows.
//!
//! As entradas de `HKCU\...\Run` guardam o caminho completo do executável. Se a pasta do programa for
//! movida ou renomeada, elas deixam de funcionar sem aviso. `repair` (chamado por `logihub repair` e pelo
//! app desktop ao abrir) refaz essas entradas apontando para o programa atual e, de passagem, troca
//! entradas antigas que usavam o `logihub.exe` pelo executável com o nome da função (veja `roles`) e
//! atualiza as cópias por função quando o `logihub.exe` mudou.

use crate::roles::{self, Role};
use std::path::{Path, PathBuf};

/// Valores do `Run` que o programa grava, com a função de cada um.
pub(crate) const ENTRIES: [(&str, Role); 4] = [
    ("logihub-watch", Role::Lights),
    ("logihub-voice", Role::Voice),
    ("logihub-mouse-watch", Role::Mouse),
    ("logihub-hub", Role::Hub),
];

/// Separa uma linha do `Run` em (executável, resto): `"C:\x\logihub.exe" watch --background`.
pub(crate) fn split_run_entry(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    let (exe, rest) = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => match line.find(' ') {
            Some(i) => (&line[..i], &line[i..]),
            None => (line, ""),
        },
    };
    (!exe.is_empty()).then(|| (exe.to_string(), rest.to_string()))
}

/// A linha corrigida de uma entrada, ou `None` se ela já está certa. `fallback_base` é o
/// `logihub.exe` a usar quando o arquivo da entrada não existe mais.
pub(crate) fn repaired_line(line: &str, role: Role, fallback_base: &Path) -> Option<String> {
    let (exe, rest) = split_run_entry(line)?;
    let exe_path = PathBuf::from(&exe);
    let has_role_name = exe_path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(role.exe_name()));
    let new_exe = if exe_path.is_file() {
        if has_role_name {
            // Já está certa; só mantém a cópia em dia com o logihub.exe ao lado dela.
            let base = exe_path.with_file_name(roles::BASE_NAME);
            if base.is_file() {
                let _ = roles::launcher_from(&base, role);
            }
            return None;
        }
        roles::launcher_from(&exe_path, role) // entrada antiga (logihub.exe): passa para o nome da função
    } else {
        roles::launcher_from(fallback_base, role) // o arquivo sumiu: usa o programa atual
    };
    if !new_exe.is_file() || new_exe == exe_path {
        return None;
    }
    Some(format!("\"{}\"{}", new_exe.display(), rest))
}

/// Conserta as entradas de inicialização; devolve uma descrição de cada uma que mudou.
#[cfg(windows)]
pub fn repair() -> Vec<String> {
    use std::process::Command;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    let fallback = roles::base_exe();
    let mut changed = Vec::new();
    for (value, role) in ENTRIES {
        let Ok(out) = Command::new("reg").args(["query", RUN_KEY, "/v", value]).output() else {
            continue;
        };
        if !out.status.success() {
            continue; // essa função não está registrada
        }
        let Some(line) = crate::voice::parse_run_entry(&String::from_utf8_lossy(&out.stdout), value) else {
            continue;
        };
        let Some(new_line) = repaired_line(&line, role, &fallback) else {
            continue;
        };
        let written = Command::new("reg")
            .args(["add", RUN_KEY, "/v", value, "/t", "REG_SZ", "/d", &new_line, "/f"])
            .output()
            .is_ok_and(|o| o.status.success());
        if written {
            changed.push(format!("{value} -> {new_line}"));
        }
    }
    changed
}

#[cfg(not(windows))]
pub fn repair() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("logihub-startup-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn splits_quoted_and_plain_entries() {
        assert_eq!(
            split_run_entry(r#""C:\Meu Programa\logihub.exe" watch --background"#),
            Some((r"C:\Meu Programa\logihub.exe".into(), " watch --background".into()))
        );
        assert_eq!(
            split_run_entry(r"C:\x\logihub.exe mouse watch"),
            Some((r"C:\x\logihub.exe".into(), " mouse watch".into()))
        );
        assert_eq!(split_run_entry(""), None);
        assert_eq!(split_run_entry("\"sem fim"), None);
    }

    #[test]
    fn leaves_a_correct_entry_alone() {
        let dir = temp_dir("ok");
        let base = dir.join(roles::BASE_NAME);
        fs::write(&base, b"x").unwrap();
        let copy = roles::launcher_from(&base, Role::Mouse);
        let line = format!("\"{}\" mouse watch --background", copy.display());
        assert_eq!(repaired_line(&line, Role::Mouse, &base), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn moves_an_old_logihub_exe_entry_to_the_role_name() {
        let dir = temp_dir("old");
        let base = dir.join(roles::BASE_NAME);
        fs::write(&base, b"x").unwrap();
        let line = format!("\"{}\" watch --background", base.display());
        let fixed = repaired_line(&line, Role::Lights, &base).unwrap();
        assert_eq!(fixed, format!("\"{}\" watch --background", dir.join("logihub-luzes.exe").display()));
        assert!(dir.join("logihub-luzes.exe").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn points_a_missing_exe_to_the_current_program_keeping_the_arguments() {
        let dir = temp_dir("moved");
        let base = dir.join(roles::BASE_NAME);
        fs::write(&base, b"x").unwrap();
        let line = r#""C:\pasta\que\sumiu\logihub-bluevoice.exe" voice run --background --dll "C:\g hub\x.dll""#;
        let fixed = repaired_line(line, Role::Voice, &base).unwrap();
        assert_eq!(
            fixed,
            format!(
                "\"{}\" voice run --background --dll \"C:\\g hub\\x.dll\"",
                dir.join("logihub-bluevoice.exe").display()
            )
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn does_nothing_when_there_is_no_program_to_point_to() {
        let dir = temp_dir("none");
        let base = dir.join("nao-existe").join(roles::BASE_NAME);
        assert_eq!(repaired_line(r#""C:\sumiu\logihub.exe" watch --background"#, Role::Lights, &base), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
