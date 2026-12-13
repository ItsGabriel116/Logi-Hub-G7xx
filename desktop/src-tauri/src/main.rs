#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // sem janela de console no app

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Mutex,
};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, State, WindowEvent,
};

/// Fechar ou minimizar a janela manda o aplicativo para a bandeja (ligado por padrão).
struct TraySetting(AtomicBool);

fn tray_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("LogiHub").join("tray.txt"))
}

/// Pasta usada antes da pasta atual (a opção da bandeja é herdada de lá).
fn old_tray_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Logi Hub").join("tray.txt"))
}

fn load_tray_setting() -> bool {
    tray_file()
        .and_then(|p| fs::read_to_string(p).ok())
        .or_else(|| old_tray_file().and_then(|p| fs::read_to_string(p).ok()))
        .map_or(true, |t| t.trim() != "0")
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn get_tray_setting(state: State<'_, TraySetting>) -> bool {
    state.0.load(Ordering::Relaxed)
}

#[tauri::command]
fn set_tray_setting(state: State<'_, TraySetting>, enabled: bool) -> Result<(), String> {
    state.0.store(enabled, Ordering::Relaxed);
    let path = tray_file().ok_or("A variável APPDATA não está disponível.")?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Não foi possível criar {}: {e}", dir.display()))?;
    }
    fs::write(&path, if enabled { "1" } else { "0" }).map_err(|e| format!("Não foi possível salvar a opção: {e}"))
}

#[derive(Default)]
struct AudioProcess {
    child: Mutex<Option<Child>>,
    log_path: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct WatchProcess {
    child: Mutex<Option<Child>>,
}

/// Monitor de DPI do mouse (`logihub mouse watch`).
#[derive(Default)]
struct MouseWatchProcess {
    child: Mutex<Option<Child>>,
}

/// Há um logihub.exe segurando o mutex `instance` (por exemplo, o `voice run` ou o `watch` que o
/// Windows iniciou no logon)? É o mesmo mutex que o logihub.exe usa para permitir uma única instância.
fn instance_running(instance: &str) -> bool {
    logihub::watch::is_running(instance)
}

fn voice_running() -> bool { instance_running("logihub-voice") }
fn watch_running() -> bool { instance_running("logihub-watch") }
fn mouse_watch_running() -> bool { instance_running("logihub-mouse") }
/// `logihub background`: as funções rodam em um único processo, que não se encerra por função.
fn hub_running() -> bool { instance_running("logihub-hub") }
const HUB_MESSAGE: &str = "Rodando no modo background (um processo só). Para encerrar, use \"logihub background stop\".";

/// Monitoramento do `voice run` em execução (o logihub.exe grava PID e monitoramento em voice.pid).
fn background_monitor() -> Option<String> {
    let path = PathBuf::from(std::env::var_os("APPDATA")?).join("LogiHub").join("voice.pid");
    let text = fs::read_to_string(path).ok()?;
    text.lines().nth(1).map(str::trim).filter(|m| !m.is_empty() && *m != "-").map(String::from)
}

/// Processos filhos (logihub.exe) sem abrir janela de console.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

// As funções em segundo plano rodam como logihub-luzes.exe, logihub-bluevoice.exe e logihub-dpi.exe
// (cópias do logihub.exe), e não todas como "logihub.exe": veja `logihub::roles`.
use logihub::roles;

/// Executável com o nome da função (cópia do logihub.exe ao lado do aplicativo).
fn role_exe(role: roles::Role) -> Result<PathBuf, String> {
    Ok(roles::launcher_from(&cli_path()?, role))
}

fn cli_path() -> Result<PathBuf, String> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let beside = current.with_file_name("logihub.exe");
    if beside.is_file() { return Ok(beside); }
    let resources = current.parent().unwrap_or_else(|| std::path::Path::new(".")).join("resources").join("logihub.exe");
    if resources.is_file() { return Ok(resources); }
    Err("Não encontrei logihub.exe. Coloque-o na mesma pasta de Logi Hub.".into())
}

fn audio_log_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from)
        .ok_or_else(|| "A variável APPDATA não está disponível.".to_string())?;
    let dir = base.join("LogiHub").join("logs");
    fs::create_dir_all(&dir).map_err(|e| format!("Não foi possível criar {}: {e}", dir.display()))?;
    Ok(dir.join("bluevoice-audio.log"))
}

fn read_log(path: &PathBuf) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| format!("Não foi possível ler o log: {e}"))
}

/// Roda um comando curto da biblioteca no próprio processo (sem abrir um logihub.exe) e devolve o texto
/// que ele escreveria no terminal. Os comandos que ficam em execução (watch, voice run...) não passam
/// por aqui: têm processo próprio, iniciado pelos comandos `start_*`.
fn run_in_process(args: &[&str]) -> Result<String, String> {
    let outcome = logihub::cli::run_captured(args.iter().map(|a| a.to_string()).collect());
    let mut text = outcome.stdout;
    let err = outcome.stderr.trim();
    if !err.is_empty() {
        if !text.is_empty() { text.push('\n'); }
        text.push_str(err);
    }
    if outcome.code == 0 {
        Ok(if text.trim().is_empty() { "Comando concluído.".into() } else { text })
    } else {
        Err(if text.trim().is_empty() { format!("Comando terminou com código {}.", outcome.code) } else { text })
    }
}

#[tauri::command]
async fn run_cli(args: Vec<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if args.is_empty() { return Err("Nenhum comando informado.".into()); }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run_in_process(&args)
    }).await.map_err(|e| format!("A consulta ao logihub falhou: {e}"))?
}

#[tauri::command]
fn start_audio(state: State<'_, AudioProcess>, monitor: bool) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar processo de áudio.")?;
    if let Some(child) = slot.as_mut() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Ok("O processo de áudio já está iniciado.".into());
        }
        *slot = None;
    }
    if voice_running() {
        return Ok("O áudio já está rodando em segundo plano.".into());
    }

    let exe = role_exe(roles::Role::Voice)?;
    let log_path = audio_log_path()?;
    let mut log = OpenOptions::new().create(true).write(true).truncate(true).open(&log_path)
        .map_err(|e| format!("Não foi possível criar o log {}: {e}", log_path.display()))?;
    writeln!(log, "Iniciando: {} voice run", exe.display()).map_err(|e| e.to_string())?;
    log.flush().map_err(|e| e.to_string())?;
    let stderr = log.try_clone().map_err(|e| e.to_string())?;

    let mut command = Command::new(exe);
    command.args(["voice", "run"]);
    if monitor {
        command.args(["--monitor", "G733"]);
    }
    let child = quiet(&mut command).stdin(Stdio::null())
        .stdout(Stdio::from(log)).stderr(Stdio::from(stderr)).spawn()
        .map_err(|e| format!("Não foi possível iniciar o áudio: {e}"))?;

    *state.log_path.lock().map_err(|_| "Falha ao guardar o caminho do log.")? = Some(log_path);
    *slot = Some(child);
    Ok("Processo iniciado; aguardando inicialização do Blue VO!CE.".into())
}

#[tauri::command]
fn stop_audio(state: State<'_, AudioProcess>) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar processo de áudio.")?;
    let Some(mut child) = slot.take() else {
        if voice_running() {
            if hub_running() { return Ok(HUB_MESSAGE.into()); }
            // Processo iniciado fora do aplicativo (inicialização do Windows): quem encerra é o logihub.exe.
            return run_in_process(&["voice", "stop"]).map(|_| "Processamento de áudio encerrado.".to_string());
        }
        return Ok("O processamento não está em execução.".into());
    };
    if child.try_wait().map_err(|e| e.to_string())?.is_none() {
        child.kill().map_err(|e| format!("Não foi possível encerrar o áudio: {e}"))?;
        let _ = child.wait();
    }
    Ok("Processamento de áudio encerrado.".into())
}

#[tauri::command]
fn audio_status(state: State<'_, AudioProcess>) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar processo de áudio.")?;
    let log_path = state.log_path.lock().map_err(|_| "Falha ao acessar o log.")?.clone();
    let log = log_path.as_ref().map(read_log).unwrap_or_default();

    if let Some(child) = slot.as_mut() {
        match child.try_wait().map_err(|e| e.to_string())? {
            None => {
                let last_active = log.rfind("Blue VO!CE ativo:");
                let last_error = log.rfind("logihub voice:");
                if last_active.is_some() && last_active > last_error {
                    return Ok(format!("ATIVO\n{log}"));
                }
                if last_error.is_some() {
                    return Ok(format!("AGUARDANDO\n{log}"));
                }
                return Ok(format!("INICIANDO\n{log}"));
            }
            Some(status) => {
                *slot = None;
                return Ok(format!("ENCERRADO (código {status})\n{log}"));
            }
        }
    }
    if voice_running() {
        let mut text = String::from("ATIVO\nBlue VO!CE ativo: em segundo plano (iniciado com o Windows)");
        if let Some(monitor) = background_monitor() {
            text.push_str(&format!("\nmonitoramento ativo: {monitor}"));
        }
        return Ok(text);
    }
    if log.trim().is_empty() { Ok("PARADO".into()) } else { Ok(format!("PARADO\n{log}")) }
}


#[tauri::command]
fn start_watch(state: State<'_, WatchProcess>) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar o monitor de reconexão.")?;
    if let Some(child) = slot.as_mut() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Ok("O monitor de reconexão já está ativo.".into());
        }
        *slot = None;
    }
    if watch_running() {
        // Já existe um watch (o do Windows, por exemplo): outro sairia na hora e o switch voltaria a desligar.
        return Ok("O monitor de reconexão já está ativo.".into());
    }
    let child = quiet(Command::new(role_exe(roles::Role::Lights)?).args(["watch", "--background"]))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("Não foi possível iniciar o watch: {e}"))?;
    *slot = Some(child);
    Ok("Monitor de reconexão iniciado.".into())
}

#[tauri::command]
fn stop_watch(state: State<'_, WatchProcess>) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar o monitor de reconexão.")?;
    let Some(mut child) = slot.take() else {
        if watch_running() {
            if hub_running() { return Ok(HUB_MESSAGE.into()); }
            // Iniciado fora do aplicativo (inicialização do Windows): quem encerra é o logihub.exe.
            return run_in_process(&["watch", "stop"]).map(|_| "Monitor de reconexão encerrado.".to_string());
        }
        return Ok("O monitor não está em execução.".into());
    };
    if child.try_wait().map_err(|e| e.to_string())?.is_none() {
        child.kill().map_err(|e| format!("Não foi possível encerrar o watch: {e}"))?;
        let _ = child.wait();
    }
    Ok("Monitor de reconexão encerrado.".into())
}

#[tauri::command]
fn watch_status(state: State<'_, WatchProcess>) -> Result<bool, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar o monitor de reconexão.")?;
    if let Some(child) = slot.as_mut() {
        match child.try_wait().map_err(|e| e.to_string())? {
            None => Ok(true),
            Some(_) => { *slot = None; Ok(watch_running()) }
        }
    } else {
        Ok(watch_running())
    }
}

#[tauri::command]
fn start_mouse_watch(state: State<'_, MouseWatchProcess>) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar o aviso de DPI.")?;
    if let Some(child) = slot.as_mut() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Ok("O aviso de DPI já está ativo.".into());
        }
        *slot = None;
    }
    if mouse_watch_running() {
        return Ok("O aviso de DPI já está ativo.".into());
    }
    let child = quiet(Command::new(role_exe(roles::Role::Mouse)?).args(["mouse", "watch", "--background"]))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("Não foi possível iniciar o aviso de DPI: {e}"))?;
    *slot = Some(child);
    Ok("Aviso de troca de DPI ativado.".into())
}

#[tauri::command]
fn stop_mouse_watch(state: State<'_, MouseWatchProcess>) -> Result<String, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar o aviso de DPI.")?;
    if let Some(mut child) = slot.take() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            child.kill().map_err(|e| format!("Não foi possível encerrar o aviso de DPI: {e}"))?;
            let _ = child.wait();
        }
        return Ok("Aviso de troca de DPI desativado.".into());
    }
    if mouse_watch_running() {
        if hub_running() { return Ok(HUB_MESSAGE.into()); }
        // Iniciado fora do aplicativo (inicialização do Windows): quem encerra é o logihub.exe.
        return run_in_process(&["mouse", "watch", "stop"]).map(|_| "Aviso de troca de DPI desativado.".to_string());
    }
    Ok("O aviso de DPI não está em execução.".into())
}

#[tauri::command]
fn mouse_watch_status(state: State<'_, MouseWatchProcess>) -> Result<bool, String> {
    let mut slot = state.child.lock().map_err(|_| "Falha ao acessar o aviso de DPI.")?;
    if let Some(child) = slot.as_mut() {
        match child.try_wait().map_err(|e| e.to_string())? {
            None => return Ok(true),
            Some(_) => *slot = None,
        }
    }
    Ok(mouse_watch_running())
}

/* ---------- atualização pelo release do GitHub ---------- */

/// Versão do programa em execução (a mesma do release que o gerou).
#[tauri::command]
fn app_version() -> String {
    logihub::update::current_version().to_string()
}

/// Consulta o último release do repositório. Não baixa nem altera nada.
#[tauri::command]
async fn check_update() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        logihub::update::check().map(|c| {
            serde_json::json!({ "current": c.current, "latest": c.latest, "available": c.available, "notes": c.notes, "pageUrl": c.page_url })
        })
    })
    .await
    .map_err(|e| format!("A verificação falhou: {e}"))?
}

/// Baixa o release, confere o SHA-256, troca os executáveis, abre o novo programa e fecha este.
/// Só é chamado depois da confirmação do usuário na interface.
#[tauri::command]
async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    let done = tauri::async_runtime::spawn_blocking(|| {
        let release = logihub::update::fetch_latest()?;
        logihub::update::install(&release)
    })
    .await
    .map_err(|e| format!("A atualização falhou: {e}"))??;
    Command::new(&done.relaunch)
        .arg("--updated")
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .spawn()
        .map_err(|e| format!("Atualizado para {}, mas não foi possível reabrir o programa: {e}. Abra-o manualmente.", done.version))?;
    app.exit(0);
    Ok(())
}

/// Ao abrir: apaga os `.old` de uma atualização anterior e, se acabou de atualizar, conserta as entradas
/// de inicialização (as cópias por função são refeitas a partir do logihub.exe novo).
fn after_start() {
    let updated = std::env::args().any(|a| a == "--updated");
    std::thread::spawn(move || {
        // O programa antigo ainda pode estar fechando: dá um tempo antes de apagar o que ele deixou.
        std::thread::sleep(std::time::Duration::from_secs(3));
        logihub::update::cleanup_old();
        if updated {
            let _ = run_in_process(&["repair"]);
        }
    });
}

fn main() {
    // Depois de uma atualização, o programa novo espera o antigo fechar: com instância única, os dois não
    // poderiam coexistir, e o novo desistiria ao achar o antigo ainda aberto.
    if let Some(pid) = std::env::args().skip_while(|a| a != "--wait-pid").nth(1).and_then(|p| p.parse::<u32>().ok()) {
        logihub::winsys::process::wait_exit(pid, 15_000);
    }

    tauri::Builder::default()
        // Uma janela só: abrir o Logi Hub de novo traz a janela que já existe para a frente (inclusive da bandeja).
        // Este plugin precisa ser o primeiro a ser registrado.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .manage(AudioProcess::default()).manage(WatchProcess::default()).manage(MouseWatchProcess::default())
        .manage(TraySetting(AtomicBool::new(load_tray_setting())))
        .setup(|app| {
            after_start();
            let open = MenuItem::with_id(app, "show", "Abrir Logi Hub", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .tooltip("Logi Hub")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if !window.state::<TraySetting>().0.load(Ordering::Relaxed) { return; }
            match event {
                WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); let _ = window.hide(); }
                WindowEvent::Resized(_) if window.is_minimized().unwrap_or(false) => { let _ = window.hide(); }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![run_cli, start_audio, stop_audio, audio_status, start_watch, stop_watch, watch_status, start_mouse_watch, stop_mouse_watch, mouse_watch_status, get_tray_setting, set_tray_setting, app_version, check_update, install_update])
        .run(tauri::generate_context!()).expect("erro ao iniciar Logi Hub");
}
