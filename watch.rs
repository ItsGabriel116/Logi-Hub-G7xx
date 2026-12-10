//! Modo em segundo plano: restaura a iluminação definida quando o fone é religado, o
//! dongle é reconectado ou o PC volta da suspensão. Só escreve na RAM do fone
//! (nunca na flash), então repetir o comando não desgasta a memória.

use std::thread::sleep;
use std::time::{Duration, SystemTime};

use crate::g733::Headset;
use crate::hidpp::Result;
use crate::lights::Light;

/// Intervalo entre verificações.
const POLL: Duration = Duration::from_secs(2);
/// Verificações seguidas em que o comando é reenviado após o fone aparecer
/// (o firmware pode reacender o LED logo depois de ligar).
const BURST: u32 = 3;
/// Reenvio de segurança, caso um religamento rápido passe despercebido.
const REFRESH_TICKS: u32 = 15; // 15 x 2 s = 30 s
/// Um intervalo maior que isto indica que o PC esteve suspenso.
const SLEEP_GAP: Duration = Duration::from_secs(10);

/// Decide quando reenviar o comando.
#[derive(Default)]
struct Policy {
    /// Verificações seguidas com o fone online (0 = offline).
    online_ticks: u32,
}

impl Policy {
    fn tick(&mut self, online: bool) -> bool {
        if !online {
            self.online_ticks = 0;
            return false;
        }
        self.online_ticks = self.online_ticks.wrapping_add(1).max(1);
        self.online_ticks <= BURST || self.online_ticks % REFRESH_TICKS == 0
    }

    fn reset(&mut self) {
        self.online_ticks = 0;
    }
}

/// Captura a configuração de iluminação atualmente definida no headset.
fn capture_lights(h: &Headset) -> Vec<(u8, Light)> {
    h.zones().unwrap_or_default().into_iter()
        .filter_map(|zone| h.light(zone.index).ok().map(|light| (zone.index, light)))
        .collect()
}

/// Reaplica a configuração capturada, sem gravar repetidamente na flash.
fn apply_lights(h: &Headset, lights: &[(u8, Light)]) -> Result<()> {
    for (zone, light) in lights {
        h.set_light(*zone, light, false)?;
    }
    Ok(())
}

fn saved_modified() -> Option<SystemTime> {
    std::fs::metadata(crate::lights::saved_path()).and_then(|m| m.modified()).ok()
}

/// `logihub watch [--background]`, `logihub watch stop` e `logihub watch autostart`.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(|a| a.to_lowercase()).as_deref() {
        Some("stop") | Some("parar") => finish(cmd_stop()),
        Some("autostart") | Some("inicializacao") | Some("inicialização") => finish(cmd_autostart()),
        _ => watch(args.iter().any(|a| a == "--background")),
    }
}

fn finish(r: std::result::Result<(), String>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("logihub: {e}");
            1
        }
    }
}

/// Arquivo com o PID do `watch` em execução (para `watch stop`).
fn pid_path() -> std::path::PathBuf {
    crate::voice::config_dir().join("watch.pid")
}

/// Texto de `watch autostart`. A interface não depende dele, mas ajuda no terminal.
fn describe_autostart(registered: bool, running: bool) -> String {
    format!(
        "inicialização: {}\nem execução: {}",
        if registered { "ligada" } else { "desligada" },
        if running { "sim" } else { "não" }
    )
}

/// Laço principal; só termina quando o processo é encerrado.
pub fn watch(background: bool) -> i32 {
    if !single_instance("logihub-watch") {
        if !background {
            eprintln!("logihub: já existe um \"watch\" rodando");
        }
        return 1;
    }
    // Para `watch stop` saber quem encerrar.
    let pid_file = pid_path();
    if let Some(dir) = pid_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&pid_file, crate::voice::pid_file_text(std::process::id(), None));
    if background {
        hide_console();
    } else {
        println!("mantendo a iluminação definida ao reconectar (Ctrl+C para sair)");
    }

    let mut headset: Option<Headset> = None;
    let mut policy = Policy::default();
    // A iluminação escolhida fica em disco (`lights.txt`): sobrevive a atualizações do programa,
    // ao fone religar com o padrão de fábrica e a reinícios do monitor.
    let mut desired_lights: Vec<(u8, Light)> = crate::lights::load_saved();
    let mut saved_stamp = saved_modified();
    let mut last = SystemTime::now();
    let mut was_online = false;
    loop {
        let now = SystemTime::now();
        if now.duration_since(last).map_or(false, |d| d > SLEEP_GAP) {
            headset = None;
            policy.reset();
        }
        last = now;

        if headset.is_none() {
            headset = Headset::open().ok();
        }
        let state = headset.as_ref().map(|h| h.battery());
        let online = matches!(&state, Some(Ok(b)) if b.active);
        // Erro de comunicação: reabre na próxima volta (dongle removido etc.).
        if matches!(state, Some(Err(_))) {
            headset = None;
        }
        if !background && online != was_online {
            println!("{}", if online { "fone conectado" } else { "fone desconectado" });
        }
        was_online = online;

        // O usuário escolheu outra iluminação (por `logihub lights` ou pela interface): reaplica já.
        let stamp = saved_modified();
        if stamp != saved_stamp {
            saved_stamp = stamp;
            desired_lights = crate::lights::load_saved();
            policy.reset();
        }

        if online && desired_lights.is_empty() {
            if let Some(h) = &headset {
                desired_lights = capture_lights(h);
                let _ = crate::lights::save_lights(&desired_lights);
                saved_stamp = saved_modified();
                if !background {
                    println!("configuração de iluminação capturada ({} zonas)", desired_lights.len());
                }
            }
        }

        if policy.tick(online) {
            if let Some(h) = &headset {
                if let Err(e) = apply_lights(h, &desired_lights) {
                    if !background {
                        eprintln!("logihub: falha ao apagar: {e}");
                    }
                    headset = None;
                    policy.reset();
                }
            }
        }
        sleep(POLL);
    }
}

// --- Windows ----------------------------------------------------------------------

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn FreeConsole() -> i32;
    fn CreateMutexW(attrs: *const u8, initial_owner: i32, name: *const u16) -> *mut u8;
    fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> *mut u8;
    fn CloseHandle(handle: *mut u8) -> i32;
}

#[cfg(windows)]
pub fn hide_console() {
    // SAFETY: chamada sem argumentos; apenas desanexa o console do processo.
    unsafe {
        FreeConsole();
    }
}

#[cfg(windows)]
pub fn single_instance(instance_name: &str) -> bool {
    const ERROR_ALREADY_EXISTS: i32 = 183;
    let mutex_name = format!("Local\\{}\0", instance_name);
    let name: Vec<u16> = mutex_name.encode_utf16().collect();
    // SAFETY: `name` termina em zero; o handle fica aberto até o processo sair.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let err = std::io::Error::last_os_error().raw_os_error();
    !handle.is_null() && err != Some(ERROR_ALREADY_EXISTS)
}

/// Há outro processo segurando o mutex `instance_name` (o mesmo de `single_instance`)?
#[cfg(windows)]
pub fn is_running(instance_name: &str) -> bool {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let mutex_name = format!("Local\\{}\0", instance_name);
    let name: Vec<u16> = mutex_name.encode_utf16().collect();
    // SAFETY: `name` termina em zero; o handle aberto é fechado logo em seguida.
    unsafe {
        let handle = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
        if handle.is_null() {
            return false;
        }
        CloseHandle(handle);
    }
    true
}

#[cfg(not(windows))]
pub fn is_running(_instance_name: &str) -> bool {
    false
}

#[cfg(not(windows))]
pub fn hide_console() {}

#[cfg(not(windows))]
pub fn single_instance(_instance_name: &str) -> bool {
    true
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "logihub-watch";

/// Registra o `watch` para iniciar no logon e, a menos que `no_start`, já o inicia.
#[cfg(windows)]
pub fn install(no_start: bool) -> Result<()> {
    use crate::hidpp::Error;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    if crate::hub::is_installed() {
        return Err(Error::msg(crate::hub::INSTALLED_MESSAGE));
    }
    // Roda como logihub-luzes.exe (cópia do logihub.exe), para se distinguir no Gerenciador de Tarefas.
    let exe = crate::roles::launcher(crate::roles::Role::Lights);
    let line = format!("\"{}\" watch --background", exe.display());
    let status = Command::new("reg")
        .args(["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &line, "/f"])
        .status()
        .map_err(|e| Error::msg(format!("reg add: {e}")))?;
    if !status.success() {
        return Err(Error::msg("não foi possível gravar no registro"));
    }
    if no_start {
        println!("instalado: inicia com o Windows no próximo logon");
        return Ok(());
    }
    Command::new(&exe)
        .args(["watch", "--background"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map_err(|e| Error::msg(format!("iniciar: {e}")))?;
    println!("instalado: inicia com o Windows e já está rodando");
    println!("processo: {} (não mova o logihub.exe; se mover, rode \"install\" de novo)", exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(())
}

#[cfg(windows)]
pub fn uninstall() -> Result<()> {
    use crate::hidpp::Error;
    let status = std::process::Command::new("reg")
        .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
        .status()
        .map_err(|e| Error::msg(format!("reg delete: {e}")))?;
    if !status.success() {
        return Err(Error::msg("nada para remover (ou o registro recusou)"));
    }
    println!("removido da inicialização; \"logihub watch stop\" encerra o que estiver rodando");
    Ok(())
}

/// Encerra o `watch` em execução, inclusive o que o Windows iniciou no logon.
#[cfg(windows)]
fn cmd_stop() -> std::result::Result<(), String> {
    if crate::voice::stop_instance("logihub-watch", &pid_path(), "watch")? {
        println!("watch encerrado");
    } else {
        println!("não há \"watch\" em execução");
    }
    Ok(())
}

#[cfg(windows)]
fn cmd_autostart() -> std::result::Result<(), String> {
    let out = std::process::Command::new("reg")
        .args(["query", RUN_KEY, "/v", RUN_VALUE])
        .output()
        .map_err(|e| format!("reg query: {e}"))?;
    let registered = out.status.success() && crate::voice::parse_run_entry(&String::from_utf8_lossy(&out.stdout), RUN_VALUE).is_some();
    println!("{}", describe_autostart(registered, is_running("logihub-watch")));
    Ok(())
}

#[cfg(not(windows))]
fn cmd_stop() -> std::result::Result<(), String> {
    Err("\"watch stop\" só existe no Windows".into())
}

#[cfg(not(windows))]
fn cmd_autostart() -> std::result::Result<(), String> {
    Err("\"watch autostart\" só existe no Windows".into())
}

#[cfg(not(windows))]
pub fn install(_no_start: bool) -> Result<()> {
    Err(crate::hidpp::Error::msg("\"install\" só existe no Windows"))
}

#[cfg(not(windows))]
pub fn uninstall() -> Result<()> {
    Err(crate::hidpp::Error::msg("\"uninstall\" só existe no Windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_in_burst_then_periodically() {
        let mut p = Policy::default();
        let hits: Vec<u32> = (1..=31).filter_map(|i| p.tick(true).then_some(i)).collect();
        assert_eq!(hits, vec![1, 2, 3, 15, 30]);
    }

    #[test]
    fn autostart_text() {
        assert_eq!(describe_autostart(true, true), "inicialização: ligada\nem execução: sim");
        assert_eq!(describe_autostart(false, false), "inicialização: desligada\nem execução: não");
    }

    #[test]
    fn reapplies_after_reconnect() {
        let mut p = Policy::default();
        for _ in 0..5 {
            p.tick(true);
        }
        assert!(!p.tick(false));
        assert!(p.tick(true));
    }
}
