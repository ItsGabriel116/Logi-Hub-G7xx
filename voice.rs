//! Subcomando `logihub voice`: Blue VO!CE (processamento de voz da Logitech) sem o G HUB.
//!
//! O DSP é o da DLL do APO que vem com o G HUB (`logi_audio_dts_studio_capture_apo.dll`); este
//! programa não a distribui, só a carrega. Veja `bluevoice/` para os detalhes.

// Fora do Windows não há áudio: alguns itens só são usados lá.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

use crate::bluevoice::params::{self, find_preset, Params, PARAMS, PRESETS};

pub const DLL_NAME: &str = "logi_audio_dts_studio_capture_apo.dll";
const DEFAULT_INPUT: &str = "G733";
const DEFAULT_OUTPUT: &str = "CABLE Input";

pub const USAGE: &str = "\
  logihub voice run               processa o microfone do G733 e envia ao cabo virtual
      opções: --input <trecho do nome>   (padrão: G733)
              --output <trecho do nome>  (padrão: CABLE Input)
              --monitor <trecho do nome>  (opcional; ex.: G733 para ouvir a voz processada)
              --dll <caminho>            (padrão: procura a do G HUB)
              --background               sem janela (para o install)
  logihub voice devices           microfones e saídas que o Windows mostra
  logihub voice show              estado atual: preset, estágios, DLL
  logihub voice on | off          liga/desliga o efeito (sem parar o processo)
  logihub voice presets           lista os presets
  logihub voice preset <nome>     aplica um preset
  logihub voice params            todos os parâmetros, com faixa e valor atual
  logihub voice set <param> <valor>   ex.: logihub voice set comp.thresh -24
                                   (ganhos em dB; chaves .enable aceitam on/off)
  logihub voice reset             volta ao neutro
  logihub voice install | uninstall   inicia o \"voice run\" com o Windows
      install aceita as mesmas opções do run (ex.: --monitor G733) e já reinicia o processo
              --no-start                 só registra na inicialização, sem iniciar agora
  logihub voice autostart         mostra se inicia com o Windows, com monitoramento, e se está rodando
  logihub voice stop              encerra o \"voice run\" que estiver rodando
";

/// Argumentos: posicionais e `--flag valor` / `--flag=valor` (`--background` é booleana).
#[derive(Default, Debug, PartialEq)]
struct Flags {
    pos: Vec<String>,
    input: Option<String>,
    output: Option<String>,
    monitor: Option<String>,
    dll: Option<String>,
    params: Option<String>,
    background: bool,
    no_start: bool,
}

fn parse_flags(args: &[String]) -> Result<Flags, String> {
    let mut f = Flags::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        let Some(k) = a.strip_prefix("--") else {
            // "-3" etc. são valores, não flags
            f.pos.push(a.clone());
            continue;
        };
        let (key, inline) = match k.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (k, None),
        };
        if key == "background" {
            f.background = true;
            continue;
        }
        if key == "no-start" {
            f.no_start = true;
            continue;
        }
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args.get(i).ok_or_else(|| format!("--{key} precisa de um valor"))?;
                i += 1;
                v.clone()
            }
        };
        match key {
            "input" | "entrada" => f.input = Some(value),
            "output" | "saida" | "saída" => f.output = Some(value),
            "monitor" | "monitoramento" => f.monitor = Some(value),
            "dll" => f.dll = Some(value),
            "params" => f.params = Some(value),
            _ => return Err(format!("opção desconhecida: --{key}")),
        }
    }
    Ok(f)
}

// --- arquivos -------------------------------------------------------------------------

pub fn config_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    let root = base.unwrap_or_else(|| PathBuf::from("."));
    let dir = root.join("LogiHub");
    migrate_old_dir(&root, &dir);
    dir
}

/// Uma vez por execução: se só existe a pasta de dados do nome antigo (`g733`), renomeia para a nova,
/// mantendo as configurações salvas (luzes, parâmetros do Blue VO!CE, cópias do mouse).
fn migrate_old_dir(root: &std::path::Path, dir: &std::path::Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let old = root.join("g733");
        if old.is_dir() && !dir.exists() {
            let _ = std::fs::rename(&old, dir);
        }
    });
}

fn params_path(f: &Flags) -> PathBuf {
    f.params.as_deref().map(PathBuf::from).unwrap_or_else(|| config_dir().join("bluevoice.params"))
}

fn load(path: &Path) -> Params {
    std::fs::read_to_string(path).map(|t| Params::parse(&t)).unwrap_or_default()
}

/// Grava por arquivo temporário + rename, para o `run` nunca ler um arquivo pela metade.
fn save(path: &Path, p: &Params) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("params.tmp");
    std::fs::write(&tmp, p.to_text()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Procura `DLL_NAME` até `depth` níveis abaixo de `dir`.
fn search(dir: &Path, depth: u32) -> Option<PathBuf> {
    let direct = dir.join(DLL_NAME);
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    subdirs.sort();
    subdirs.into_iter().find_map(|d| search(&d, depth - 1))
}

/// Onde está a DLL: `--dll`, variável `LOGIHUB_APO_DLL`, a pasta de configuração, a do programa e,
/// por fim, as pastas do G HUB.
fn find_dll(explicit: Option<&str>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        let p = PathBuf::from(p);
        return if p.is_file() { Ok(p) } else { Err(format!("{} não existe", p.display())) };
    }
    if let Some(p) = std::env::var_os("LOGIHUB_APO_DLL").map(PathBuf::from) {
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut roots: Vec<(PathBuf, u32)> = vec![(config_dir(), 0)];
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        roots.push((dir, 0));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var).map(PathBuf::from) {
            roots.push((base.join("LGHUB"), 8));
            roots.push((base.join("Logitech"), 8));
        }
    }
    if let Some(win) = std::env::var_os("SystemRoot").map(PathBuf::from) {
        roots.push((win.join("System32"), 0));
    }
    roots.into_iter().find_map(|(dir, depth)| search(&dir, depth)).ok_or_else(|| {
        format!(
            "não achei {DLL_NAME}. Ela vem com o G HUB: copie-a para {} ou informe o caminho com --dll \
             (ou na variável LOGIHUB_APO_DLL)",
            config_dir().display()
        )
    })
}

// --- texto ----------------------------------------------------------------------------

fn fmt(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Uma linha por estágio, na ordem de processamento.
fn describe(p: &Params) -> Vec<String> {
    let ui = |n: &str| p.ui(n).unwrap_or(0.0);
    let on = |n: &str| p.get(n).is_some_and(|v| v != 0.0);
    let state = |prefix: &str, detail: String| {
        let flag = if on(&format!("{prefix}.enable")) { "ligado  " } else { "desligado" };
        format!("{flag} {detail}")
    };
    vec![
        format!("Passa-altas       {}", state("dpop", format!("{} Hz", fmt(ui("dpop.freq"))))),
        format!("Redução de ruído  {}", state("nr", format!("máx. {} dB", fmt(ui("nr.attenuation_max"))))),
        format!(
            "Gate              {}",
            state("exp", format!("limiar {} dB, {}:1", fmt(ui("exp.thresh")), fmt(ui("exp.ratio"))))
        ),
        format!(
            "EQ de voz         {}",
            state(
                "veq",
                format!(
                    "{:+} dB @{} Hz · {:+} dB @{} Hz · {:+} dB @{} Hz",
                    ui("veq.low_gain").round(),
                    fmt(ui("veq.low_freq")),
                    ui("veq.mid_gain").round(),
                    fmt(ui("veq.mid_freq")),
                    ui("veq.high_gain").round(),
                    fmt(ui("veq.high_freq"))
                )
            )
        ),
        format!(
            "De-esser          {}",
            state("des", format!("{}:1 a {} Hz", fmt(ui("des.ratio")), fmt(ui("des.freq"))))
        ),
        format!(
            "Compressor        {}",
            state(
                "comp",
                format!("limiar {} dB, {}:1, ganho {} dB", fmt(ui("comp.thresh")), fmt(ui("comp.ratio")), fmt(ui("comp.makeup")))
            )
        ),
        format!("Limitador         ligado   ganho {} dB", fmt(ui("lim.boost"))),
        format!("Nível de saída    {} dB", fmt(ui(params::VOLUME))),
    ]
}

fn preset_label(p: &Params) -> String {
    let mut cur = p.clone();
    cur.set_enabled(true);
    match PRESETS.iter().find(|pr| pr.params(true) == cur) {
        Some(pr) => pr.name.to_string(),
        None => "personalizado".to_string(),
    }
}

fn parse_value(name: &str, text: &str) -> Result<f32, String> {
    if params::is_integer(name) {
        return match text.to_lowercase().as_str() {
            "1" | "on" | "sim" | "ligado" | "true" => Ok(1.0),
            "0" | "off" | "nao" | "não" | "desligado" | "false" => Ok(0.0),
            _ => Err(format!("{name}: use on/off (recebeu {text:?})")),
        };
    }
    text.replace(',', ".").parse::<f32>().map_err(|_| format!("{name}: {text:?} não é um número"))
}

fn canonical(name: &str) -> &str {
    match name {
        "volume" | "saida" | "saída" | "output" => params::VOLUME,
        other => other,
    }
}

// --- comandos -------------------------------------------------------------------------

pub fn run(args: &[String]) -> i32 {
    let (sub, rest) = match args.split_first() {
        Some((s, r)) => (s.to_lowercase(), r),
        None => ("show".to_string(), args),
    };
    let flags = match parse_flags(rest) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("logihub voice: {e}");
            return 2;
        }
    };
    let result = match sub.as_str() {
        "run" | "rodar" | "iniciar" => cmd_run(&flags),
        "devices" | "dispositivos" => cmd_devices(),
        "show" | "status" | "mostrar" => cmd_show(&flags),
        "on" | "ligar" => cmd_enable(&flags, true),
        "off" | "desligar" => cmd_enable(&flags, false),
        "presets" => cmd_presets(),
        "preset" => cmd_preset(&flags),
        "params" | "parametros" | "parâmetros" => cmd_params(&flags),
        "set" | "definir" => cmd_set(&flags),
        "reset" | "zerar" => cmd_reset(&flags),
        "install" | "instalar" => cmd_install(&flags),
        "uninstall" | "desinstalar" => cmd_uninstall(),
        "autostart" | "inicializacao" | "inicialização" => cmd_autostart(),
        "stop" | "parar" => cmd_stop(),
        "help" | "ajuda" | "-h" | "--help" => {
            print!("USO\n{USAGE}");
            Ok(())
        }
        other => Err(format!("subcomando desconhecido {other:?}\n\nUSO\n{USAGE}")),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("logihub voice: {e}");
            1
        }
    }
}

fn cmd_show(f: &Flags) -> Result<(), String> {
    let path = params_path(f);
    let p = load(&path);
    let label = preset_label(&p);
    println!("Blue VO!CE: {}   preset: {}", if p.enabled() { "ligado" } else { "desligado" }, label);
    for line in describe(&p) {
        println!("  {line}");
    }
    println!("\nparâmetros: {}", path.display());
    match find_dll(f.dll.as_deref()) {
        Ok(d) => println!("DLL: {}", d.display()),
        Err(e) => println!("DLL: {e}"),
    }
    Ok(())
}

fn cmd_enable(f: &Flags, on: bool) -> Result<(), String> {
    let path = params_path(f);
    let mut p = load(&path);
    p.set_enabled(on);
    save(&path, &p)?;
    println!("Blue VO!CE {}", if on { "ligado" } else { "desligado" });
    Ok(())
}

fn cmd_presets() -> Result<(), String> {
    for p in PRESETS {
        println!("  {:<22} {}", p.id, p.name);
        println!("  {:<22} {}", "", p.about);
    }
    Ok(())
}

fn cmd_preset(f: &Flags) -> Result<(), String> {
    let Some(q) = f.pos.first() else {
        return Err("informe o preset (veja \"logihub voice presets\")".into());
    };
    let preset = find_preset(q).ok_or_else(|| format!("preset {q:?} não existe (veja \"logihub voice presets\")"))?;
    let path = params_path(f);
    let keep = load(&path).enabled();
    save(&path, &preset.params(keep))?;
    println!("preset aplicado: {}", preset.name);
    Ok(())
}

fn cmd_params(f: &Flags) -> Result<(), String> {
    let p = load(&params_path(f));
    for def in PARAMS {
        let cur = p.ui(def.name).unwrap_or(0.0);
        let range = match (params::is_integer(def.name), def.range) {
            (true, _) => "on/off".to_string(),
            (false, Some((lo, hi))) => format!("{} a {} {}", fmt(lo), fmt(hi), def.unit),
            (false, None) => String::new(),
        };
        let value = if params::is_integer(def.name) {
            (if cur != 0.0 { "on" } else { "off" }).to_string()
        } else {
            format!("{} {}", fmt(cur), def.unit)
        };
        println!("  {:<24} {:<14} {}", def.name, value.trim_end(), range.trim_end());
    }
    Ok(())
}

fn cmd_set(f: &Flags) -> Result<(), String> {
    let (Some(name), Some(text)) = (f.pos.first(), f.pos.get(1)) else {
        return Err("uso: logihub voice set <parâmetro> <valor>   (veja \"logihub voice params\")".into());
    };
    let name = canonical(name);
    let value = parse_value(name, text)?;
    let path = params_path(f);
    let mut p = load(&path);
    p.set_ui(name, value)?;
    save(&path, &p)?;
    println!("{name} = {}", text);
    Ok(())
}

fn cmd_reset(f: &Flags) -> Result<(), String> {
    let path = params_path(f);
    let keep = load(&path).enabled();
    save(&path, &PRESETS[0].params(keep))?;
    println!("voltou ao neutro");
    Ok(())
}

// --- inicialização com o Windows (parte sem dependência do sistema) -------------------------

/// Instância do `voice run` em execução: o PID e, se houver, o trecho do nome do monitoramento.
fn pid_path() -> PathBuf {
    config_dir().join("voice.pid")
}

/// Duas linhas: o PID e o monitoramento (`-` quando não há). A interface lê o arquivo para
/// saber se o processo em segundo plano está monitorando.
pub(crate) fn pid_file_text(pid: u32, monitor: Option<&str>) -> String {
    format!("{pid}\n{}\n", monitor.unwrap_or("-"))
}

pub(crate) fn parse_pid_file(text: &str) -> Option<(u32, Option<String>)> {
    let mut lines = text.lines();
    let pid = lines.next()?.trim().parse().ok()?;
    let monitor = lines.next().map(str::trim).filter(|m| !m.is_empty() && *m != "-").map(String::from);
    Some((pid, monitor))
}

/// A linha de comando gravada no `Run` (a parte depois de `REG_SZ`), a partir da saída de
/// `reg query <chave> /v <valor>`.
pub(crate) fn parse_run_entry(reg_output: &str, value_name: &str) -> Option<String> {
    reg_output.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(value_name)?.trim_start();
        let data = rest.strip_prefix("REG_SZ")?.trim();
        (!data.is_empty()).then(|| data.to_string())
    })
}

/// O que veio depois de `--monitor` na linha de comando (com ou sem aspas).
fn monitor_of(command_line: &str) -> Option<String> {
    let rest = command_line.split_once("--monitor")?.1.trim_start();
    if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"').map(|(name, _)| name.to_string())
    } else {
        rest.split_whitespace().next().map(String::from)
    }
}

/// Texto de `voice autostart`. A interface procura por estas frases.
fn describe_autostart(entry: Option<&str>, running: bool) -> String {
    let (start, monitor) = match entry {
        Some(line) => (
            "ligada".to_string(),
            match monitor_of(line) {
                Some(name) => format!("ligado ({name})"),
                None => "desligado".to_string(),
            },
        ),
        None => ("desligada".to_string(), "desligado".to_string()),
    };
    format!(
        "inicialização: {start}\nmonitoramento: {monitor}\nem execução: {}",
        if running { "sim" } else { "não" }
    )
}

/// `tasklist /FO CSV /NH` de um PID: só confirma que é mesmo um logihub (o `logihub.exe` ou uma das
/// cópias por função, veja `roles`) antes de encerrá-lo.
fn tasklist_is_logihub(output: &str) -> bool {
    let first = output.trim_start().strip_prefix('"').and_then(|rest| rest.split('"').next());
    first.is_some_and(crate::roles::is_logihub_name)
}

// --- áudio / Windows --------------------------------------------------------------------

#[cfg(windows)]
fn cmd_devices() -> Result<(), String> {
    let (ins, outs) = crate::bluevoice::audio::devices()?;
    println!("Microfones:");
    for n in &ins {
        println!("  {n}");
    }
    println!("\nSaídas:");
    for n in &outs {
        println!("  {n}");
    }
    println!("\nUse --input / --output com um trecho do nome (padrões: {DEFAULT_INPUT:?} e {DEFAULT_OUTPUT:?}).");
    Ok(())
}

#[cfg(windows)]
fn cmd_run(f: &Flags) -> Result<(), String> {
    if !crate::watch::single_instance("logihub-voice") {
        return Err("já existe um \"voice run\" rodando".into());
    }
    let dll = find_dll(f.dll.as_deref())?;
    let opts = crate::bluevoice::audio::Options {
        dll,
        params_file: params_path(f),
        input: f.input.clone().unwrap_or_else(|| DEFAULT_INPUT.into()),
        output: f.output.clone().unwrap_or_else(|| DEFAULT_OUTPUT.into()),
        monitor: f.monitor.clone(),
    };
    if f.background {
        crate::watch::hide_console();
    } else {
        println!("Blue VO!CE: {} → {}  (Ctrl+C para sair)", opts.input, opts.output);
    }
    // Para `voice stop` e para a interface saberem quem está rodando.
    let pid_file = pid_path();
    if let Some(dir) = pid_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&pid_file, pid_file_text(std::process::id(), f.monitor.as_deref()));
    let result = crate::bluevoice::audio::run(&opts, !f.background);
    let _ = std::fs::remove_file(&pid_file);
    result
}

/// Para `background install --voice ...`: confere agora que a DLL existe (e não só no próximo logon) e
/// devolve as opções com `--dll` já resolvida, como o `voice install` faz.
pub fn resolve_install_args(args: &[String]) -> Result<Vec<String>, String> {
    let f = parse_flags(args)?;
    let dll = find_dll(f.dll.as_deref())?;
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--dll" {
            i += 2; // o valor antigo sai
            continue;
        }
        if !args[i].starts_with("--dll=") {
            out.push(args[i].clone());
        }
        i += 1;
    }
    out.push("--dll".into());
    out.push(dll.display().to_string());
    Ok(out)
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "logihub-voice";

#[cfg(windows)]
fn cmd_install(f: &Flags) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    if crate::hub::is_installed() {
        return Err(crate::hub::INSTALLED_MESSAGE.into());
    }
    let dll = find_dll(f.dll.as_deref())?; // falha agora, não no próximo logon
    // Roda como logihub-bluevoice.exe (cópia do logihub.exe), para se distinguir no Gerenciador de Tarefas.
    let exe = crate::roles::launcher(crate::roles::Role::Voice);
    // Opções que o usuário passou (a DLL já resolvida, para não depender da busca no logon).
    let mut extra: Vec<(&str, String)> = Vec::new();
    if let Some(v) = &f.input {
        extra.push(("--input", v.clone()));
    }
    if let Some(v) = &f.output {
        extra.push(("--output", v.clone()));
    }
    if let Some(v) = &f.monitor {
        extra.push(("--monitor", v.clone()));
    }
    extra.push(("--dll", dll.display().to_string()));
    if let Some(v) = &f.params {
        extra.push(("--params", v.clone()));
    }

    let mut line = format!("\"{}\" voice run --background", exe.display());
    for (flag, v) in &extra {
        line.push_str(&format!(" {flag} \"{v}\""));
    }
    let status = Command::new("reg")
        .args(["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &line, "/f"])
        .status()
        .map_err(|e| format!("reg add: {e}"))?;
    if !status.success() {
        return Err("não foi possível gravar no registro".into());
    }
    if f.no_start {
        println!("instalado: inicia com o Windows no próximo logon");
        return Ok(());
    }
    // Quem já estava rodando (com as opções antigas) sai; senão o novo processo desistiria.
    stop_running()?;
    let mut cmd = Command::new(&exe);
    cmd.args(["voice", "run", "--background"]);
    for (flag, v) in &extra {
        cmd.arg(flag).arg(v);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map_err(|e| format!("iniciar: {e}"))?;
    println!("instalado: inicia com o Windows e já está rodando");
    println!("processo: {} (não mova o logihub.exe; se mover, rode \"voice install\" de novo)", exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(())
}

#[cfg(windows)]
fn cmd_uninstall() -> Result<(), String> {
    let status = std::process::Command::new("reg")
        .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
        .status()
        .map_err(|e| format!("reg delete: {e}"))?;
    if !status.success() {
        return Err("nada para remover (ou o registro recusou)".into());
    }
    println!("removido da inicialização; \"logihub voice stop\" encerra o que estiver rodando");
    Ok(())
}

/// Encerra o `voice run` em execução. `false` se não havia nenhum.
#[cfg(windows)]
fn stop_running() -> Result<bool, String> {
    stop_instance("logihub-voice", &pid_path(), "voice run")
}

/// Encerra o logihub.exe que segura o mutex `instance` (o PID vem de `pid_file`). `false` se não havia.
#[cfg(windows)]
pub(crate) fn stop_instance(instance: &str, pid_file: &std::path::Path, label: &str) -> Result<bool, String> {
    use std::process::Command;
    use std::time::{Duration, Instant};

    if !crate::watch::is_running(instance) {
        return Ok(false);
    }
    let (pid, _) = std::fs::read_to_string(pid_file)
        .ok()
        .and_then(|t| parse_pid_file(&t))
        .ok_or_else(|| format!("não achei o PID do \"{label}\"; encerre o logihub.exe no Gerenciador de Tarefas"))?;
    let listed = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .map_err(|e| format!("tasklist: {e}"))?;
    if !tasklist_is_logihub(&String::from_utf8_lossy(&listed.stdout)) {
        return Err(format!("o PID {pid} não é um logihub.exe; encerre o processo no Gerenciador de Tarefas"));
    }
    let killed = Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).output().map_err(|e| format!("taskkill: {e}"))?;
    if !killed.status.success() {
        return Err(format!("não foi possível encerrar o PID {pid}"));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while crate::watch::is_running(instance) {
        if Instant::now() > deadline {
            return Err("o processo foi encerrado, mas o Windows ainda não o liberou; tente de novo".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(pid_file);
    Ok(true)
}

#[cfg(windows)]
fn cmd_stop() -> Result<(), String> {
    if stop_running()? {
        println!("áudio encerrado");
    } else {
        println!("não há \"voice run\" em execução");
    }
    Ok(())
}

#[cfg(windows)]
fn cmd_autostart() -> Result<(), String> {
    let out = std::process::Command::new("reg")
        .args(["query", RUN_KEY, "/v", RUN_VALUE])
        .output()
        .map_err(|e| format!("reg query: {e}"))?;
    let entry = if out.status.success() { parse_run_entry(&String::from_utf8_lossy(&out.stdout), RUN_VALUE) } else { None };
    println!("{}", describe_autostart(entry.as_deref(), crate::watch::is_running("logihub-voice")));
    Ok(())
}

#[cfg(not(windows))]
fn windows_only<T>() -> Result<T, String> {
    Err("o processamento de áudio só existe no Windows (a configuração — show, preset, set — funciona em qualquer sistema)".into())
}

#[cfg(not(windows))]
fn cmd_devices() -> Result<(), String> {
    windows_only()
}

#[cfg(not(windows))]
fn cmd_run(_: &Flags) -> Result<(), String> {
    windows_only()
}

#[cfg(not(windows))]
fn cmd_install(_: &Flags) -> Result<(), String> {
    windows_only()
}

#[cfg(not(windows))]
fn cmd_uninstall() -> Result<(), String> {
    windows_only()
}

#[cfg(not(windows))]
fn cmd_stop() -> Result<(), String> {
    windows_only()
}

#[cfg(not(windows))]
fn cmd_autostart() -> Result<(), String> {
    windows_only()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn flags_parse_positionals_values_and_negative_numbers() {
        let f = parse_flags(&s(&["comp.thresh", "-24", "--input", "G733", "--output=CABLE", "--background"])).unwrap();
        assert_eq!(f.pos, s(&["comp.thresh", "-24"]));
        assert_eq!(f.input.as_deref(), Some("G733"));
        assert_eq!(f.output.as_deref(), Some("CABLE"));
        assert!(f.background);
        assert!(parse_flags(&s(&["--zzz", "1"])).is_err());
        assert!(parse_flags(&s(&["--input"])).unwrap_err().contains("precisa de um valor"));
    }

    #[test]
    fn values_parse_with_comma_and_on_off() {
        assert_eq!(parse_value("comp.thresh", "-24,5").unwrap(), -24.5);
        assert_eq!(parse_value("dpop.enable", "on").unwrap(), 1.0);
        assert_eq!(parse_value("dpop.enable", "não").unwrap(), 0.0);
        assert!(parse_value("dpop.enable", "talvez").is_err());
        assert!(parse_value("dpop.freq", "abc").is_err());
        assert_eq!(canonical("volume"), "micopt.volume");
        assert_eq!(canonical("dpop.freq"), "dpop.freq");
    }

    #[test]
    fn describe_and_label_for_the_screenshot_preset() {
        let p = find_preset("perfecta").unwrap().params(true);
        assert_eq!(preset_label(&p), "Voz Perfecta 2021 - AA");
        let lines = describe(&p);
        assert!(lines[0].contains("ligado") && lines[0].contains("90 Hz"), "{}", lines[0]);
        assert!(lines[1].contains("-25 dB"), "{}", lines[1]);
        assert!(lines[2].contains("-35 dB"), "{}", lines[2]);
        assert!(lines[3].contains("+11 dB @220 Hz") && lines[3].contains("@5000 Hz"), "{}", lines[3]);
        assert!(lines[4].contains("10:1"), "{}", lines[4]);
        assert!(lines[5].contains("-20 dB"), "{}", lines[5]);
        assert!(lines[6].contains("-2 dB"), "{}", lines[6]);
        let mut edited = p.clone();
        edited.set_ui("comp.thresh", -30.0).unwrap();
        assert_eq!(preset_label(&edited), "personalizado");
        assert_eq!(preset_label(&Params::default()), "Neutro");
        // ligar/desligar não muda o nome do preset
        let mut off = p;
        off.set_enabled(false);
        assert_eq!(preset_label(&off), "Voz Perfecta 2021 - AA");
    }

    #[test]
    fn save_and_load_round_trip_with_commands() {
        let dir = std::env::temp_dir().join(format!("logihub-voice-test-{}", std::process::id()));
        let path = dir.join("bluevoice.params");
        let flags = Flags { params: Some(path.display().to_string()), pos: s(&["comp.thresh", "-30"]), ..Flags::default() };
        cmd_set(&flags).unwrap();
        assert_eq!(load(&path).get("comp.thresh"), Some(-30.0));
        let bad = Flags { params: flags.params.clone(), pos: s(&["comp.thresh", "-300"]), ..Flags::default() };
        assert!(cmd_set(&bad).unwrap_err().contains("fora da faixa"));
        assert_eq!(load(&path).get("comp.thresh"), Some(-30.0), "valor recusado não grava");
        let v = Flags { params: flags.params.clone(), pos: s(&["volume", "-6"]), ..Flags::default() };
        cmd_set(&v).unwrap();
        assert!((load(&path).ui("micopt.volume").unwrap() + 6.0).abs() < 1e-3);
        cmd_enable(&Flags { params: flags.params.clone(), ..Flags::default() }, false).unwrap();
        assert!(!load(&path).enabled());
        cmd_preset(&Flags { params: flags.params.clone(), pos: s(&["perfecta"]), ..Flags::default() }).unwrap();
        let p = load(&path);
        assert!(!p.enabled(), "o preset mantém o liga/desliga");
        assert_eq!(p.get("dpop.freq"), Some(90.0));
        cmd_reset(&Flags { params: flags.params.clone(), ..Flags::default() }).unwrap();
        assert_eq!(load(&path).get("dpop.enable"), Some(0.0));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn no_start_flag_is_boolean() {
        let f = parse_flags(&s(&["--no-start", "--monitor", "G733"])).unwrap();
        assert!(f.no_start);
        assert_eq!(f.monitor.as_deref(), Some("G733"));
        assert!(!parse_flags(&s(&["--monitor", "G733"])).unwrap().no_start);
    }

    #[test]
    fn pid_file_round_trip() {
        assert_eq!(parse_pid_file(&pid_file_text(4242, Some("G733"))), Some((4242, Some("G733".into()))));
        assert_eq!(parse_pid_file(&pid_file_text(7, None)), Some((7, None)));
        assert_eq!(parse_pid_file("7"), Some((7, None)), "arquivo só com o PID");
        assert_eq!(parse_pid_file("abc\n-\n"), None);
        assert_eq!(parse_pid_file(""), None);
    }

    #[test]
    fn reads_the_run_entry_from_reg_query_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    \
                   logihub-voice    REG_SZ    \"C:\\logi hub\\logihub.exe\" voice run --background --monitor \"G733\" --dll \"C:\\x.dll\"\r\n\r\n";
        let line = parse_run_entry(out, "logihub-voice").unwrap();
        assert!(line.starts_with("\"C:\\logi hub\\logihub.exe\" voice run"), "{line}");
        assert_eq!(monitor_of(&line).as_deref(), Some("G733"));
        // outro valor com prefixo parecido não conta
        assert_eq!(parse_run_entry("    logihub-watch    REG_SZ    x --background", "logihub-voice"), None);
        assert_eq!(parse_run_entry("", "logihub-voice"), None);
    }

    #[test]
    fn monitor_is_found_with_and_without_quotes() {
        assert_eq!(monitor_of("logihub.exe voice run --monitor G733 --dll x").as_deref(), Some("G733"));
        assert_eq!(monitor_of("logihub.exe voice run --monitor \"Fones G733\" --dll x").as_deref(), Some("Fones G733"));
        assert_eq!(monitor_of("logihub.exe voice run --background --dll x"), None);
    }

    #[test]
    fn autostart_text_is_what_the_interface_looks_for() {
        let on = describe_autostart(Some("logihub.exe voice run --background --monitor \"G733\""), true);
        assert_eq!(on, "inicialização: ligada\nmonitoramento: ligado (G733)\nem execução: sim");
        let no_monitor = describe_autostart(Some("logihub.exe voice run --background"), false);
        assert_eq!(no_monitor, "inicialização: ligada\nmonitoramento: desligado\nem execução: não");
        let off = describe_autostart(None, true);
        assert_eq!(off, "inicialização: desligada\nmonitoramento: desligado\nem execução: sim");
    }

    #[test]
    fn tasklist_output_identifies_logihub() {
        assert!(tasklist_is_logihub("\"logihub.exe\",\"1234\",\"Console\",\"1\",\"12.000 K\"\r\n"));
        assert!(tasklist_is_logihub("\"LOGIHUB.EXE\",\"1\",\"Console\",\"1\",\"1 K\""));
        assert!(tasklist_is_logihub("\"logihub-luzes.exe\",\"1\",\"Console\",\"1\",\"1 K\""));
        assert!(tasklist_is_logihub("\"logihub-bluevoice.exe\",\"1\",\"Console\",\"1\",\"1 K\""));
        assert!(tasklist_is_logihub("\"logihub-dpi.exe\",\"1\",\"Console\",\"1\",\"1 K\""));
        assert!(!tasklist_is_logihub("\"logihub-desktop.exe\",\"1\",\"Console\",\"1\",\"1 K\""));
        assert!(!tasklist_is_logihub("INFO: No tasks are running which match the specified criteria."));
        assert!(!tasklist_is_logihub("\"chrome.exe\",\"1234\",\"Console\",\"1\",\"12.000 K\""));
    }

    #[test]
    fn finds_the_dll_inside_nested_g_hub_folders() {
        let root = std::env::temp_dir().join(format!("logihub-dll-test-{}", std::process::id()));
        let deep = root.join("depots").join("1234").join("apo");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join(DLL_NAME), b"x").unwrap();
        assert_eq!(search(&root, 8), Some(deep.join(DLL_NAME)));
        assert_eq!(search(&root, 1), None, "respeita o limite de profundidade");
        let explicit = deep.join(DLL_NAME);
        assert_eq!(find_dll(Some(explicit.to_str().unwrap())).unwrap(), explicit);
        assert!(find_dll(Some("/não/existe.dll")).is_err());
        std::fs::remove_dir_all(&root).ok();
    }
}
