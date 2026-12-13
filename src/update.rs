//! Atualização pelo próprio programa: consulta o último release do GitHub, confere o SHA-256 do pacote,
//! e troca `logihub.exe` e `logihub-desktop.exe` pelos novos.
//!
//! Fluxo: [`check`] diz se há versão mais nova; [`install`] baixa o `.zip` do release, confere o `.sha256`
//! publicado junto, extrai só os dois executáveis para uma pasta temporária e os troca na pasta do programa.
//! O Windows não deixa apagar um `.exe` em uso, mas deixa renomeá-lo: o antigo vira `*.exe.old` e é
//! apagado na próxima abertura ([`cleanup_old`]). Se qualquer troca falhar, tudo volta ao que era.
//!
//! O SHA-256 protege contra download corrompido. Quem controla o repositório controla o release; por isso
//! as URLs aceitas são só as de download do próprio repositório.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Repositório consultado (dono/nome).
pub const REPO: &str = "ItsGabriel116/Logi-Hub-G7xx";
/// Executáveis que o pacote traz e que são trocados.
pub const EXES: [&str; 2] = ["logihub.exe", "logihub-desktop.exe"];

const MAX_ZIP_BYTES: u64 = 100 * 1024 * 1024;
const MAX_EXE_BYTES: u64 = 200 * 1024 * 1024;

/// Um release publicado no GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// `1.2.3` (sem o `v`).
    pub version: String,
    /// Texto das notas do release.
    pub notes: String,
    /// Página do release.
    pub page_url: String,
    pub zip_name: String,
    pub zip_url: String,
    pub sha_url: String,
}

/// Resultado de [`check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub notes: String,
    pub page_url: String,
}

/// A versão deste programa (a mesma do workspace Cargo).
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `1.2.3` ou `v1.2.3` → `(1, 2, 3)`.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let version = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some(version)
}

/// `latest` é uma versão mais nova que `current`? Versões ilegíveis nunca contam como mais novas.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

fn trusted_download_url(url: &str) -> bool {
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/"))
}

/// Lê o JSON de `GET /repos/{REPO}/releases/latest`.
pub fn parse_release(json: &str) -> Result<Release, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("resposta inesperada do GitHub: {e}"))?;
    let tag = value["tag_name"].as_str().ok_or("o release não tem tag")?;
    let version = tag.trim_start_matches('v').to_string();
    parse_version(&version).ok_or_else(|| format!("tag de release inesperada: {tag}"))?;

    let assets = value["assets"].as_array().ok_or("o release não tem arquivos")?;
    let find = |suffix: &str| {
        assets.iter().find_map(|a| {
            let name = a["name"].as_str()?;
            let url = a["browser_download_url"].as_str()?;
            (name.starts_with("logi-hub-") && name.ends_with(suffix)).then(|| (name.to_string(), url.to_string()))
        })
    };
    let (zip_name, zip_url) = find("-windows-x64.zip").ok_or("o release não tem o pacote .zip do Windows")?;
    let (_, sha_url) = find("-windows-x64.zip.sha256").ok_or("o release não tem o arquivo .sha256")?;
    if !trusted_download_url(&zip_url) || !trusted_download_url(&sha_url) {
        return Err("o release aponta para um endereço de download inesperado".into());
    }
    Ok(Release {
        version,
        notes: value["body"].as_str().unwrap_or("").trim().to_string(),
        page_url: value["html_url"].as_str().unwrap_or("").to_string(),
        zip_name,
        zip_url,
        sha_url,
    })
}

/// O hash de `file_name` num arquivo `.sha256` (`<hash>  <arquivo>`).
pub fn parse_sha256(text: &str, file_name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?.to_lowercase();
        let name = parts.next()?.trim_start_matches('*');
        (name == file_name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn agent() -> ureq::Agent {
    let tls = native_tls::TlsConnector::new().expect("TLS do sistema indisponível");
    ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(60))
        .user_agent(concat!("logihub/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut request = agent().get(url).set("Accept", "application/vnd.github+json");
    // Opcional: um token em LOGIHUB_GITHUB_TOKEN eleva o limite de consultas da API (60/h por IP sem ele).
    // Só vai para api.github.com, nunca para os endereços de download.
    if url.starts_with("https://api.github.com/") {
        if let Ok(token) = std::env::var("LOGIHUB_GITHUB_TOKEN") {
            if !token.trim().is_empty() {
                request = request.set("Authorization", &format!("Bearer {}", token.trim()));
            }
        }
    }
    let response = request
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "ainda não há release publicado".to_string(),
            ureq::Error::Status(403 | 429, _) => "o GitHub limitou as consultas; tente de novo mais tarde".to_string(),
            other => format!("sem conexão com o GitHub: {other}"),
        })?;
    let mut bytes = Vec::new();
    response.into_reader().take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("falha ao baixar: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err("o arquivo baixado é grande demais".into());
    }
    Ok(bytes)
}

/// O release mais recente do repositório.
pub fn fetch_latest() -> Result<Release, String> {
    let body = get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), 2 * 1024 * 1024)?;
    parse_release(&String::from_utf8_lossy(&body))
}

/// Há versão mais nova que a deste programa?
pub fn check() -> Result<Check, String> {
    let release = fetch_latest()?;
    Ok(Check {
        current: current_version().to_string(),
        available: is_newer(&release.version, current_version()),
        latest: release.version,
        notes: release.notes,
        page_url: release.page_url,
    })
}

/// Extrai de `zip_bytes` só os executáveis de [`EXES`] (pelo nome do arquivo, ignorando pastas) para `dest`.
/// Devolve os nomes extraídos; erro se faltar algum.
pub fn extract_exes(zip_bytes: &[u8], dest: &Path) -> Result<Vec<String>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|e| format!("pacote inválido: {e}"))?;
    fs::create_dir_all(dest).map_err(|e| format!("não foi possível criar {}: {e}", dest.display()))?;
    let mut done = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| format!("pacote inválido: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        // Só o nome final conta: nada de caminhos do pacote chegando ao disco (zip-slip).
        let Some(name) = entry.name().rsplit(['/', '\\']).next().map(str::to_string) else { continue };
        let Some(exe) = EXES.iter().find(|e| e.eq_ignore_ascii_case(&name)) else { continue };
        let mut bytes = Vec::new();
        (&mut entry).take(MAX_EXE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("falha ao extrair {exe}: {e}"))?;
        if bytes.len() as u64 > MAX_EXE_BYTES || bytes.len() < 1024 {
            return Err(format!("{exe} tem um tamanho inesperado no pacote"));
        }
        fs::write(dest.join(exe), &bytes).map_err(|e| format!("falha ao gravar {exe}: {e}"))?;
        done.push((*exe).to_string());
    }
    for exe in EXES {
        if !done.iter().any(|d| d == exe) {
            return Err(format!("o pacote não contém {exe}"));
        }
    }
    Ok(done)
}

fn old_name(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".old");
    path.with_file_name(name)
}

/// Troca cada arquivo de `names` em `dir` pelo de mesmo nome em `staged`. O atual vira `<nome>.old`.
/// Se algo falhar, os que já foram trocados voltam ao que eram.
pub fn swap_in(dir: &Path, staged: &Path, names: &[&str]) -> Result<(), String> {
    let mut swapped: Vec<(PathBuf, PathBuf)> = Vec::new(); // (atual, .old)
    for name in names {
        let current = dir.join(name);
        let old = old_name(&current);
        let step = (|| -> Result<(), String> {
            let _ = fs::remove_file(&old);
            let had_current = current.exists();
            if had_current {
                fs::rename(&current, &old).map_err(|e| format!("não foi possível preparar {name}: {e}"))?;
            }
            if let Err(e) = fs::rename(staged.join(name), &current).or_else(|_| fs::copy(staged.join(name), &current).map(|_| ())) {
                if had_current {
                    let _ = fs::rename(&old, &current);
                }
                return Err(format!("não foi possível gravar {name}: {e}"));
            }
            if had_current {
                swapped.push((current.clone(), old.clone()));
            }
            Ok(())
        })();
        if let Err(e) = step {
            for (current, old) in swapped.into_iter().rev() {
                let _ = fs::remove_file(&current);
                let _ = fs::rename(&old, &current);
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Apaga os `*.exe.old` deixados por uma atualização anterior (chame ao abrir o programa).
pub fn cleanup_old() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    for name in EXES {
        let _ = fs::remove_file(old_name(&dir.join(name)));
    }
}

/// O que [`install`] fez.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    /// O programa a abrir de novo (o `logihub-desktop.exe` novo, na mesma pasta).
    pub relaunch: PathBuf,
}

/// Baixa o release `release`, confere o SHA-256 e troca os executáveis ao lado do programa em execução.
/// Não reinicia nada: quem chamou decide (o app desktop abre o novo e fecha).
pub fn install(release: &Release) -> Result<Installed, String> {
    if !is_newer(&release.version, current_version()) {
        return Err("já está na versão mais recente".into());
    }
    let dir = crate::roles::base_exe().parent().map(Path::to_path_buf).ok_or("não achei a pasta do programa")?;
    if !dir.join(EXES[0]).is_file() {
        return Err(format!("{} não está na pasta {}", EXES[0], dir.display()));
    }

    let zip = get(&release.zip_url, MAX_ZIP_BYTES)?;
    let expected = parse_sha256(&String::from_utf8_lossy(&get(&release.sha_url, 4096)?), &release.zip_name)
        .ok_or("o arquivo .sha256 do release não tem o hash do pacote")?;
    if sha256_hex(&zip) != expected {
        return Err("o pacote baixado não confere com o SHA-256 publicado; nada foi alterado".into());
    }

    let staged = std::env::temp_dir().join(format!("logihub-update-{}", release.version));
    let _ = fs::remove_dir_all(&staged);
    let result = extract_exes(&zip, &staged).and_then(|_| swap_in(&dir, &staged, &EXES));
    let _ = fs::remove_dir_all(&staged);
    result.map_err(|e| format!("{e}. Se a pasta exige permissão de administrador, mova o Logi Hub para uma pasta sua."))?;

    Ok(Installed { version: release.version.clone(), relaunch: dir.join(EXES[1]) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("logihub-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            for (name, data) in files {
                writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        out
    }

    #[test]
    fn compares_versions_as_numbers() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("v1.1.0", "1.0.9"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.1"));
        assert!(!is_newer("1.9.0", "1.10.0"));
        assert!(!is_newer("lixo", "1.0.0"));
        assert!(!is_newer("1.0", "1.0.0"));
    }

    #[test]
    fn parses_the_latest_release_json() {
        let base = format!("https://github.com/{REPO}/releases/download/v1.0.1");
        let json = format!(
            r#"{{"tag_name":"v1.0.1","body":"  notas  ","html_url":"https://github.com/{REPO}/releases/tag/v1.0.1","assets":[
            {{"name":"logi-hub-v1.0.1-windows-x64.zip.sha256","browser_download_url":"{base}/logi-hub-v1.0.1-windows-x64.zip.sha256"}},
            {{"name":"logi-hub-v1.0.1-windows-x64.zip","browser_download_url":"{base}/logi-hub-v1.0.1-windows-x64.zip"}}]}}"#
        );
        let release = parse_release(&json).unwrap();
        assert_eq!(release.version, "1.0.1");
        assert_eq!(release.notes, "notas");
        assert_eq!(release.zip_name, "logi-hub-v1.0.1-windows-x64.zip");
        assert!(release.zip_url.ends_with("-windows-x64.zip"));
        assert!(release.sha_url.ends_with(".zip.sha256"));
    }

    #[test]
    fn refuses_releases_that_point_elsewhere_or_lack_files() {
        let evil = r#"{"tag_name":"v9.9.9","assets":[
            {"name":"logi-hub-v9.9.9-windows-x64.zip","browser_download_url":"https://evil.example/x.zip"},
            {"name":"logi-hub-v9.9.9-windows-x64.zip.sha256","browser_download_url":"https://evil.example/x.sha256"}]}"#;
        assert!(parse_release(evil).unwrap_err().contains("inesperado"));
        assert!(parse_release(r#"{"tag_name":"v1.0.1","assets":[]}"#).is_err());
        assert!(parse_release(r#"{"tag_name":"latest","assets":[]}"#).is_err());
        assert!(parse_release("não é json").is_err());
    }

    #[test]
    fn reads_the_sha256_file_written_by_the_release_workflow() {
        let hash = "ab".repeat(32);
        let text = format!("{hash}  logi-hub-v1.0.1-windows-x64.zip\r\n");
        assert_eq!(parse_sha256(&text, "logi-hub-v1.0.1-windows-x64.zip"), Some(hash.clone()));
        assert_eq!(parse_sha256(&text, "outro.zip"), None);
        assert_eq!(parse_sha256("curto  logi.zip", "logi.zip"), None);
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn extracts_only_the_executables_and_ignores_paths_in_the_package() {
        let exe = vec![7u8; 4096];
        let zip = zip_with(&[
            ("logi-hub-v1.0.1-windows-x64/logihub.exe", &exe),
            ("logi-hub-v1.0.1-windows-x64/logihub-desktop.exe", &exe),
            ("logi-hub-v1.0.1-windows-x64/README.md", b"x"),
            ("../../escapou.txt", b"x"),
        ]);
        let dest = temp("extract");
        let done = extract_exes(&zip, &dest).unwrap();
        assert_eq!(done.len(), 2);
        assert!(dest.join("logihub.exe").is_file() && dest.join("logihub-desktop.exe").is_file());
        assert!(!dest.join("README.md").exists());
        assert!(!dest.parent().unwrap().join("escapou.txt").exists());
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn rejects_packages_missing_an_executable() {
        let zip = zip_with(&[("x/logihub.exe", &[1u8; 4096])]);
        let dest = temp("missing");
        assert!(extract_exes(&zip, &dest).unwrap_err().contains("logihub-desktop.exe"));
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn swap_replaces_files_keeps_the_old_ones_and_cleans_up() {
        let (dir, staged) = (temp("swap-dir"), temp("swap-staged"));
        for name in EXES {
            fs::write(dir.join(name), b"antigo").unwrap();
            fs::write(staged.join(name), b"novo").unwrap();
        }
        swap_in(&dir, &staged, &EXES).unwrap();
        for name in EXES {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"novo");
            assert_eq!(fs::read(old_name(&dir.join(name))).unwrap(), b"antigo");
        }
        let _ = (fs::remove_dir_all(&dir), fs::remove_dir_all(&staged));
    }

    #[test]
    fn swap_rolls_everything_back_when_a_file_is_missing() {
        let (dir, staged) = (temp("rollback-dir"), temp("rollback-staged"));
        for name in EXES {
            fs::write(dir.join(name), b"antigo").unwrap();
        }
        fs::write(staged.join(EXES[0]), b"novo").unwrap(); // falta o segundo
        assert!(swap_in(&dir, &staged, &EXES).is_err());
        for name in EXES {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"antigo", "{name} deveria ter voltado");
        }
        let _ = (fs::remove_dir_all(&dir), fs::remove_dir_all(&staged));
    }
}
