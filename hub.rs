//! `logihub background`: luzes do headset, aviso de DPI do mouse e (opcional) Blue VO!CE em UM processo
//! (`logihub-hub.exe`), em vez de um processo por função. É opcional: o padrão continua sendo um
//! processo por função (veja `roles`), que permite ligar e desligar cada uma separadamente.
//!
//! Neste modo, parar qualquer função pelo `stop` dela encerra o processo inteiro; use
//! `logihub background stop`.

#[cfg(windows)]
use crate::roles::Role;
use std::thread::{self, JoinHandle};

const INSTANCE: &str = "logihub-hub";

pub const USAGE: &str = "  logihub background [--no-lights] [--no-mouse] [--voice <opções do voice run>]
  logihub background install [mesmas opções] [--no-start]   inicia com o Windows (troca as 3 entradas separadas)
        o Blue VO!CE só entra com --voice, por exemplo: background install --voice --monitor G733
  logihub background uninstall | stop | autostart";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub background: bool,
    pub lights: bool,
    pub mouse: bool,
    /// `Some(opções)` liga o Blue VO!CE; tudo depois de `--voice` vai para `voice run`.
    pub voice: Option<Vec<String>>,
}

pub(crate) fn parse_options(args: &[String]) -> Options {
    let mut o = Options { background: false, lights: true, mouse: true, voice: None };
    for (i, a) in args.iter().enumerate() {
        match a.as_str() {
            "--background" => o.background = true,
            "--no-lights" | "--sem-luzes" => o.lights = false,
            "--no-mouse" | "--sem-mouse" => o.mouse = false,
            "--voice" | "--voz" => {
                o.voice = Some(args[i + 1..].to_vec());
                break;
            }
            _ => {}
        }
    }
    o
}

/// Resposta das instalações por função (`install`, `mouse install`, `voice install`) quando o modo
/// background está instalado: elas criariam de novo as entradas e as cópias separadas.
pub const INSTALLED_MESSAGE: &str = "o modo \"background\" (um processo só) está instalado; rode \"logihub background uninstall\" antes de usar a inicialização por função";

/// Registro simples de quando o hub e cada função começam e terminam: com o console oculto, é o único
/// jeito de saber por que uma função (por exemplo o Blue VO!CE sem a DLL) não ficou rodando.
fn log(msg: &str) {
    use std::io::Write;
    let dir = crate::voice::config_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("hub.log");
    if std::fs::metadata(&path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

fn pid_path() -> std::path::PathBuf {
    crate::voice::config_dir().join("hub.pid")
}

pub fn run(args: &[String]) -> i32 {
    match args.first().map(|a| a.to_lowercase()).as_deref() {
        Some("install") | Some("instalar") => finish(install(&args[1..])),
        Some("uninstall") | Some("desinstalar") => finish(uninstall()),
        Some("stop") | Some("parar") => finish(stop()),
        Some("autostart") | Some("inicializacao") | Some("inicialização") => {
            println!("{}", autostart_text());
            0
        }
        _ => start(args),
    }
}

fn finish(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("logihub: {e}");
            1
        }
    }
}

fn spawn(name: &str, f: impl FnOnce() -> i32 + Send + 'static) -> Option<JoinHandle<i32>> {
    thread::Builder::new().name(name.into()).spawn(f).ok()
}

fn start(args: &[String]) -> i32 {
    let o = parse_options(args);
    if !crate::watch::single_instance(INSTANCE) {
        if !o.background {
            eprintln!("logihub: já existe um \"background\" rodando");
        }
        return 1;
    }
    let pid_file = pid_path();
    if let Some(dir) = pid_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&pid_file, crate::voice::pid_file_text(std::process::id(), None));
    if o.background {
        crate::watch::hide_console();
    } else {
        println!("Logi Hub em segundo plano (Ctrl+C para sair)");
    }

    let background = o.background;
    log(&format!("iniciado: luzes={} dpi={} bluevoice={}", o.lights, o.mouse, o.voice.is_some()));
    let mut handles = Vec::new();
    if o.lights {
        handles.push(spawn("luzes", move || {
            let code = crate::watch::watch(background);
            log(&format!("luzes terminou (código {code})"));
            code
        }));
    }
    if o.mouse {
        handles.push(spawn("dpi", move || {
            let code = crate::mouse_cli::watch(background);
            log(&format!("dpi terminou (código {code})"));
            code
        }));
    }
    if let Some(voice_args) = o.voice {
        let mut a = vec!["run".to_string()];
        if background {
            a.push("--background".into());
        }
        a.extend(voice_args);
        handles.push(spawn("bluevoice", move || {
            let code = crate::voice::run(&a);
            log(&format!("bluevoice terminou (código {code}); rode \"logihub voice run\" no terminal para ver o motivo"));
            code
        }));
    }
    // Cada função roda para sempre; se todas terminarem (já havia outro processo com elas), sai.
    for h in handles.into_iter().flatten() {
        let _ = h.join();
    }
    let _ = std::fs::remove_file(&pid_file);
    log("encerrado");
    0
}

// --- início com o Windows ------------------------------------------------------------

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "logihub-hub";

/// O modo background está registrado para iniciar com o Windows?
#[cfg(windows)]
pub fn is_installed() -> bool {
    std::process::Command::new("reg")
        .args(["query", RUN_KEY, "/v", RUN_VALUE])
        .output()
        .map(|o| o.status.success() && crate::voice::parse_run_entry(&String::from_utf8_lossy(&o.stdout), RUN_VALUE).is_some())
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_installed() -> bool {
    false
}

#[cfg(windows)]
fn quote_if_needed(a: &str) -> String {
    if a.contains(' ') { format!("\"{a}\"") } else { a.to_string() }
}

#[cfg(windows)]
fn install(args: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    let no_start = args.iter().any(|a| a == "--no-start");
    // Tudo depois de --voice é do "voice run"; antes dele ficam as opções do próprio background.
    let (own, voice) = match args.iter().position(|a| a == "--voice" || a == "--voz") {
        Some(i) => (&args[..i], Some(&args[i + 1..])),
        None => (args, None),
    };
    let mut final_args: Vec<String> = own
        .iter()
        .filter(|a| *a != "--no-start" && *a != "--background")
        .cloned()
        .collect();
    if let Some(voice_args) = voice {
        let voice_args: Vec<String> = voice_args.iter().filter(|a| *a != "--no-start").cloned().collect();
        // Falha agora (DLL ausente, opção inválida), não no próximo logon.
        let resolved = crate::voice::resolve_install_args(&voice_args)?;
        final_args.push("--voice".into());
        final_args.extend(resolved);
    }

    let exe = crate::roles::launcher(Role::Hub);
    let mut line = format!("\"{}\" background --background", exe.display());
    for a in &final_args {
        line.push(' ');
        line.push_str(&quote_if_needed(a));
    }
    let status = Command::new("reg")
        .args(["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &line, "/f"])
        .status()
        .map_err(|e| format!("reg add: {e}"))?;
    if !status.success() {
        return Err("não foi possível gravar no registro".into());
    }
    // As três entradas separadas saem: com as duas, as funções se atropelariam.
    for value in ["logihub-watch", "logihub-voice", "logihub-mouse-watch"] {
        let _ = Command::new("reg").args(["delete", RUN_KEY, "/v", value, "/f"]).output();
    }
    if voice.is_none() {
        println!("aviso: o Blue VO!CE não está incluído, então não inicia com o Windows.");
        println!("       para incluir (com o monitoramento da voz): logihub background install --voice --monitor G733");
    }
    if no_start {
        println!("instalado: inicia com o Windows no próximo logon (as entradas separadas foram removidas)");
        return Ok(());
    }
    // Quem já roda (processos separados ou um hub com as opções antigas) sai, senão o novo desistiria.
    let dir = crate::voice::config_dir();
    let _ = crate::voice::stop_instance(INSTANCE, &pid_path(), "background");
    let _ = crate::voice::stop_instance("logihub-watch", &dir.join("watch.pid"), "watch");
    let _ = crate::voice::stop_instance("logihub-mouse", &dir.join("mouse-watch.pid"), "mouse watch");
    let _ = crate::voice::stop_instance("logihub-voice", &dir.join("voice.pid"), "voice run");
    let mut cmd = Command::new(&exe);
    cmd.arg("background").arg("--background");
    for a in &final_args {
        cmd.arg(a);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0000_0008) // DETACHED_PROCESS
        .spawn()
        .map_err(|e| format!("iniciar: {e}"))?;
    println!("instalado: inicia com o Windows e já está rodando como {}", Role::Hub.exe_name());
    Ok(())
}

#[cfg(windows)]
fn uninstall() -> Result<(), String> {
    let status = std::process::Command::new("reg")
        .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
        .status()
        .map_err(|e| format!("reg delete: {e}"))?;
    if !status.success() {
        return Err("nada para remover (ou o registro recusou)".into());
    }
    println!("removido da inicialização; \"logihub background stop\" encerra o que estiver rodando");
    println!("para voltar a um processo por função: logihub install, logihub mouse install e logihub voice install");
    Ok(())
}

#[cfg(windows)]
fn stop() -> Result<(), String> {
    if crate::voice::stop_instance(INSTANCE, &pid_path(), "background")? {
        println!("background encerrado");
    } else {
        println!("não há \"background\" em execução");
    }
    Ok(())
}

#[cfg(windows)]
fn autostart_text() -> String {
    let out = std::process::Command::new("reg").args(["query", RUN_KEY, "/v", RUN_VALUE]).output();
    let registered = out
        .map(|o| o.status.success() && crate::voice::parse_run_entry(&String::from_utf8_lossy(&o.stdout), RUN_VALUE).is_some())
        .unwrap_or(false);
    format!(
        "inicialização: {}\nem execução: {}",
        if registered { "ligada" } else { "desligada" },
        if crate::watch::is_running(INSTANCE) { "sim" } else { "não" }
    )
}

#[cfg(not(windows))]
fn install(_: &[String]) -> Result<(), String> {
    Err("\"background install\" só existe no Windows".into())
}
#[cfg(not(windows))]
fn uninstall() -> Result<(), String> {
    Err("\"background uninstall\" só existe no Windows".into())
}
#[cfg(not(windows))]
fn stop() -> Result<(), String> {
    Err("\"background stop\" só existe no Windows".into())
}
#[cfg(not(windows))]
fn autostart_text() -> String {
    "só existe no Windows".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn defaults_run_lights_and_mouse_without_voice() {
        assert_eq!(
            parse_options(&[]),
            Options { background: false, lights: true, mouse: true, voice: None }
        );
    }

    #[test]
    fn options_and_voice_arguments_are_split() {
        let o = parse_options(&s(&["--background", "--no-mouse", "--voice", "--monitor", "G733", "--no-lights"]));
        assert!(o.background);
        assert!(o.lights, "--no-lights depois de --voice pertence ao voice");
        assert!(!o.mouse);
        assert_eq!(o.voice, Some(s(&["--monitor", "G733", "--no-lights"])));
    }
}
