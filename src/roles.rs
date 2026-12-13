//! Nome de processo por função.
//!
//! Os três processos que ficam em segundo plano (luzes do headset, Blue VO!CE e aviso de DPI do
//! mouse) são o mesmo programa. Para aparecerem com nomes diferentes no Gerenciador de Tarefas,
//! cada um roda a partir de uma cópia do `logihub.exe` com o nome da função, na mesma pasta:
//!
//! | função            | processo                |
//! |-------------------|-------------------------|
//! | luzes do headset  | `logihub-luzes.exe`     |
//! | Blue VO!CE        | `logihub-bluevoice.exe` |
//! | DPI do mouse      | `logihub-dpi.exe`       |
//! | modo único (opc.) | `logihub-hub.exe`       |
//!
//! As cópias são criadas (e atualizadas, se o `logihub.exe` mudou) na hora de iniciar. Se a pasta não
//! aceitar gravação, o processo roda como `logihub.exe`, como antes. Este arquivo só usa a biblioteca
//! padrão e não depende dos outros módulos.

use std::fs;
use std::path::{Path, PathBuf};

pub const BASE_NAME: &str = "logihub.exe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// `logihub watch`: restaura a iluminação do headset ao reconectar.
    Lights,
    /// `logihub voice run`: Blue VO!CE.
    Voice,
    /// `logihub mouse watch`: aviso de troca de DPI.
    Mouse,
    /// `logihub background`: as funções acima em um único processo (opcional).
    Hub,
}

impl Role {
    pub const ALL: [Role; 4] = [Role::Lights, Role::Voice, Role::Mouse, Role::Hub];

    pub fn exe_name(self) -> &'static str {
        match self {
            Role::Lights => "logihub-luzes.exe",
            Role::Voice => "logihub-bluevoice.exe",
            Role::Mouse => "logihub-dpi.exe",
            Role::Hub => "logihub-hub.exe",
        }
    }
}

/// `logihub.exe` ou uma das cópias por função? (comparação sem diferenciar maiúsculas)
pub fn is_logihub_name(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    name == BASE_NAME || Role::ALL.iter().any(|r| r.exe_name() == name)
}

/// O `logihub.exe` original, mesmo quando este processo é uma das cópias por função ou o app desktop
/// (que chama esta biblioteca no próprio processo e mora ao lado do `logihub.exe`).
pub fn base_exe() -> PathBuf {
    let Ok(current) = std::env::current_exe() else {
        return PathBuf::from(BASE_NAME);
    };
    let name = current.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name == BASE_NAME {
        return current;
    }
    // Uma cópia por função ou o app desktop: o logihub.exe está na mesma pasta (ou em resources/).
    let beside = current.with_file_name(BASE_NAME);
    if beside.is_file() {
        return beside;
    }
    if let Some(resources) = current.parent().map(|dir| dir.join("resources").join(BASE_NAME)) {
        if resources.is_file() {
            return resources;
        }
    }
    // Sem logihub.exe por perto: copiar o próprio programa como "logihub-luzes.exe" abriria a janela do
    // app no logon, então devolve só o nome (a cópia por função falha e a entrada fica sem arquivo).
    if Role::ALL.iter().any(|r| r.exe_name() == name) {
        return current;
    }
    PathBuf::from(BASE_NAME)
}

/// Executável com o nome da função, pronto para iniciar. Nunca falha: sem cópia possível, devolve o
/// próprio `logihub.exe`.
pub fn launcher(role: Role) -> PathBuf {
    launcher_from(&base_exe(), role)
}

/// Como [`launcher`], partindo de um `logihub.exe` conhecido (o app desktop usa o que está ao lado dele).
pub fn launcher_from(base: &Path, role: Role) -> PathBuf {
    prepare(base, role).unwrap_or_else(|| base.to_path_buf())
}

fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

fn prepare(base: &Path, role: Role) -> Option<PathBuf> {
    let base_meta = fs::metadata(base).ok()?;
    let target = base.with_file_name(role.exe_name());
    if fs::metadata(&target).map(|m| same_file(&m, &base_meta)).unwrap_or(false) {
        return Some(target);
    }
    // Um .exe em execução não pode ser sobrescrito, mas pode ser renomeado: assim a cópia nova entra
    // no lugar mesmo com a antiga ainda rodando.
    let old = base.with_file_name(format!("{}.old", role.exe_name()));
    let _ = fs::remove_file(&old);
    if target.exists() {
        let _ = fs::rename(&target, &old);
    }
    if fs::copy(base, &target).is_err() {
        let _ = fs::remove_file(&target); // sobra de cópia pela metade
        if old.is_file() {
            let _ = fs::rename(&old, &target); // volta a anterior
        }
    }
    target.is_file().then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("logihub-roles-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_are_distinct_and_recognised() {
        let names: Vec<_> = Role::ALL.iter().map(|r| r.exe_name()).collect();
        assert_eq!(names, ["logihub-luzes.exe", "logihub-bluevoice.exe", "logihub-dpi.exe", "logihub-hub.exe"]);
        assert!(is_logihub_name("logihub.exe"));
        assert!(is_logihub_name("LogiHub-DPI.EXE"));
        assert!(is_logihub_name("logihub-bluevoice.exe"));
        assert!(!is_logihub_name("logihub-desktop.exe"));
        assert!(!is_logihub_name("chrome.exe"));
    }

    #[test]
    fn creates_the_copy_next_to_the_original() {
        let dir = temp_dir("create");
        let base = dir.join(BASE_NAME);
        fs::write(&base, b"v1").unwrap();
        let p = launcher_from(&base, Role::Mouse);
        assert_eq!(p, dir.join("logihub-dpi.exe"));
        assert_eq!(fs::read(&p).unwrap(), b"v1");
        // segunda chamada reaproveita
        assert_eq!(launcher_from(&base, Role::Mouse), p);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refreshes_a_stale_copy() {
        let dir = temp_dir("stale");
        let base = dir.join(BASE_NAME);
        fs::write(&base, b"v1").unwrap();
        let p = launcher_from(&base, Role::Voice);
        fs::write(&base, b"versao-nova").unwrap();
        assert_eq!(launcher_from(&base, Role::Voice), p);
        assert_eq!(fs::read(&p).unwrap(), b"versao-nova");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn falls_back_to_the_original_when_it_cannot_copy() {
        let dir = temp_dir("fallback");
        let base = dir.join("nao-existe").join(BASE_NAME);
        assert_eq!(launcher_from(&base, Role::Lights), base);
        let _ = fs::remove_dir_all(&dir);
    }
}
