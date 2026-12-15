//! Subcomandos não interativos (port de `internal/cli`).

use std::collections::HashMap;

use crate::eq::{band_label, find_preset, match_preset, EQ_PRESETS};
use crate::g733::{Headset, FEAT_EQ};
use crate::hidpp::{Error, Result};
use crate::lights::{parse_color, Effect, Light, Rgb, Zone, NAMED_COLORS};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    let colors: Vec<&str> = NAMED_COLORS.iter().map(|c| c.1).collect();
    format!(
        "logihub — controle do Logitech G733 via HID++ (sem G HUB)

USO
  logihub status                  resumo: bateria, luzes, EQ, sidetone
  logihub info                    firmware, features HID++, zonas e bandas
  logihub battery                 bateria (%, mV, carregando)

  logihub lights                  estado atual das zonas
  logihub lights off              apaga
  logihub lights static <cor>     cor fixa         [--brightness 0-100]
  logihub lights breathe <cor>    respirar         [--period ms] [--brightness 0-100]
  logihub lights cycle            ciclo de cores   [--period ms] [--brightness 0-100]
      opções: --zone logo|faixas|todas   --temp (não grava na flash)
      cor: RRGGBB, #RGB ou nome ({colors})

  logihub sidetone [0-100]        lê ou define o retorno do microfone
  logihub eq                      mostra as bandas
  logihub eq presets              lista presets
  logihub eq preset <nome>        aplica preset (um trecho basta: \"graves\")
  logihub eq set <g1,g2,...>      ganhos em dB, um por banda
  logihub eq flat                 zera tudo
  logihub eq install              instala/configura o Equalizer APO (usado pelo EQ)
  logihub autooff [minutos]       lê ou define o auto-desligar (0 = nunca)

  logihub raw <feature> <fn> [bytes...]
                               chamada HID++ crua, ex.: logihub raw 1f20 0
  logihub swcontrol-test           testa SetSWControl/GetSWControl na mesma conexão\n  logihub swcontrol-test-onebyte    testa o formato de um byte de SetSWControl\n  logihub voice <comando>         Blue VO!CE (run, devices, presets, set...)\n  logihub watch                   restaura a iluminação definida ao reconectar\n  logihub install                 inicia o watch com o Windows (e já agora)\n  logihub uninstall               remove da inicialização\n  logihub watch stop              encerra o watch que estiver rodando\n  logihub repair                  conserta as entradas de inicialização se o programa mudou de pasta\n  logihub background [--voice ...] luzes + DPI (+ Blue VO!CE) em um só processo; \"background install\" inicia com o Windows\n  logihub eq diagnose             testa os modos de gravação do EQ (para investigar InvalidArgument)\n  logihub version

MOUSE G703
{mouse}
Os comandos também aceitam os nomes em inglês (lights, battery...) e em
português (luzes, bateria...).
",
        colors = colors.join(", "),
        mouse = crate::mouse_cli::USAGE
    )
}

/// `logihub update` consulta o último release; `logihub update install` baixa, confere o SHA-256 e instala.
fn cmd_update(action: Option<&str>) -> i32 {
    let release = match crate::update::fetch_latest() {
        Ok(release) => release,
        Err(e) => {
            crate::errln!("logihub: {e}");
            return 1;
        }
    };
    let current = crate::update::current_version();
    if !crate::update::is_newer(&release.version, current) {
        crate::outln!("Você está na versão mais recente ({current}).");
        return 0;
    }
    crate::outln!("Nova versão disponível: {} (atual: {current})", release.version);
    if !release.notes.is_empty() {
        crate::outln!("\n{}\n", release.notes);
    }
    match action.map(str::to_lowercase).as_deref() {
        Some("install" | "instalar") => match crate::update::install(&release) {
            Ok(done) => {
                crate::outln!("Atualizado para {}. Abra o programa de novo para usar a nova versão.", done.version);
                0
            }
            Err(e) => {
                crate::errln!("logihub: {e}");
                1
            }
        },
        _ => {
            crate::outln!("Para instalar: logihub update install");
            0
        }
    }
}

/// Resultado de [`run_captured`]: código de saída e o texto que o comando escreveria no terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// O comando fica em execução até ser encerrado (monitores e Blue VO!CE)? Esses não podem rodar dentro
/// de outro programa: quem os inicia é um processo próprio (o app desktop os abre pelos botões).
fn keeps_running(args: &[String]) -> bool {
    let word = |i: usize| args.get(i).map(|a| a.to_lowercase());
    let second = word(1);
    let second = second.as_deref();
    let management = |s: Option<&str>| {
        matches!(
            s,
            Some("stop" | "parar" | "autostart" | "inicializacao" | "inicialização" | "install" | "instalar" | "uninstall" | "desinstalar")
        )
    };
    match word(0).as_deref() {
        Some("watch" | "vigiar" | "background" | "segundo-plano") => !management(second),
        Some("voice" | "voz") => matches!(second, Some("run" | "rodar" | "iniciar")),
        Some("mouse" | "g703") => {
            matches!(second, Some("watch" | "vigiar")) && !management(word(2).as_deref())
        }
        _ => false,
    }
}

/// Os comandos do app rodam um de cada vez (o dongle LIGHTSPEED não gosta de conversas simultâneas).
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Quanto um comando espera a vez antes de desistir com "ocupado". Sem isso, um comando lento (dongle
/// demorando a responder) faria as consultas da tela se acumularem numa fila cada vez maior.
const BUSY_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);

/// Como [`run`], mas no próprio processo e devolvendo o texto em vez de escrevê-lo no terminal.
/// É o que o app desktop usa: não abre um `logihub.exe` a cada comando.
///
/// Os comandos rodam um de cada vez; quem espera mais de 8 s pela vez recebe o código 3 ("ocupado") em vez
/// de ficar na fila. Um pânico vira código 101 com a mensagem em `stderr`, sem derrubar o programa.
pub fn run_captured(args: Vec<String>) -> Outcome {
    run_captured_within(args, BUSY_LIMIT)
}

fn run_captured_within(args: Vec<String>, wait: std::time::Duration) -> Outcome {
    use std::sync::TryLockError;

    if keeps_running(&args) {
        return Outcome {
            code: 2,
            stdout: String::new(),
            stderr: "esse comando fica em execução e não pode rodar dentro do aplicativo; use o botão correspondente ou o logihub.exe".into(),
        };
    }
    let started = std::time::Instant::now();
    let _turn = loop {
        match ONE_AT_A_TIME.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if started.elapsed() >= wait {
                    return Outcome {
                        code: 3,
                        stdout: String::new(),
                        stderr: "o dispositivo está ocupado com outro comando; tente de novo em instantes".into(),
                    };
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    };
    let (result, text) = crate::output::capture(|| run(args));
    match result {
        Ok(code) => Outcome { code, stdout: text.stdout, stderr: text.stderr },
        Err(_) => {
            let mut stderr = text.stderr;
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str("erro interno: o comando falhou inesperadamente");
            Outcome { code: 101, stdout: text.stdout, stderr }
        }
    }
}

/// Executa um subcomando e devolve o código de saída do processo.
pub fn run(args: Vec<String>) -> i32 {
    let Some(first) = args.first() else {
        crate::out!("{}", usage());
        return 0;
    };
    let cmd = first.to_lowercase();
    let rest = &args[1..];
    match cmd.as_str() {
        "-h" | "--help" | "help" | "ajuda" => {
            crate::out!("{}", usage());
            return 0;
        }
        "-v" | "--version" | "version" | "versao" | "versão" => {
            crate::outln!("logihub {VERSION}");
            return 0;
        }
        // O monitor não exige que o headset esteja conectado para iniciar.
        "voice" | "voz" => return crate::voice::run(rest),
        // O EQ é feito pelo Equalizer APO: não precisa do headset conectado.
        "eq" if !is_eq_diagnose(rest) => return finish(eq(&Args::parse(rest))),
        "watch" | "vigiar" => return crate::watch::run(rest),
        "mouse" | "g703" => return crate::mouse_cli::run(rest),
        "background" | "segundo-plano" => return crate::hub::run(rest),
        "update" | "atualizar" => return cmd_update(rest.first().map(String::as_str)),
        "repair" | "reparar" => {
            let changed = crate::startup::repair();
            for line in &changed {
                crate::outln!("reparado: {line}");
            }
            return 0;
        }
        "install" | "instalar" => return finish(crate::watch::install(rest.iter().any(|a| a == "--no-start"))),
        "uninstall" | "desinstalar" => return finish(crate::watch::uninstall()),
        _ => {}
    }

    let command: fn(&Headset, &Args) -> Result<()> = match cmd.as_str() {
        "status" => status,
        "info" => info,
        "battery" | "bateria" => battery,
        "lights" | "luzes" | "luz" => lights,
        "sidetone" => sidetone,
        "eq" => eq_diagnose,
        "autooff" | "auto-off" => auto_off,
        "raw" => raw,
        "swcontrol-test" => sw_control_test,
        "swcontrol-test-onebyte" => sw_control_test_onebyte,
        _ => {
            crate::errln!("logihub: comando desconhecido {cmd:?} (veja logihub help)");
            return 2;
        }
    };

    let h = match Headset::open() {
        Ok(h) => h,
        Err(e) => {
            crate::errln!("logihub: dongle não encontrado: {}", explain(&e));
            return 1;
        }
    };
    match command(&h, &Args::parse(rest)) {
        Ok(()) => 0,
        Err(e) => {
            crate::errln!("logihub: {}", explain(&e));
            1
        }
    }
}

fn finish(r: Result<()>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            crate::errln!("logihub: {e}");
            1
        }
    }
}

fn explain(e: &Error) -> String {
    match e {
        Error::Timeout => "o fone não respondeu — está ligado e pareado com o dongle?".into(),
        Error::NotFound => {
            "receptor LIGHTSPEED do G733 não encontrado — conecte o dongle USB e confira se o \
             G HUB não está segurando o dispositivo"
                .into()
        }
        other => other.to_string(),
    }
}

// --- argumentos -----------------------------------------------------------------

/// Separa posicionais de `--flags` (as flags podem aparecer em qualquer lugar).
struct Args {
    pos: Vec<String>,
    flags: HashMap<String, String>,
}

impl Args {
    fn parse(input: &[String]) -> Args {
        let mut a = Args { pos: Vec::new(), flags: HashMap::new() };
        let mut i = 0;
        while i < input.len() {
            let s = &input[i];
            i += 1;
            let Some(k) = s.strip_prefix("--") else {
                a.pos.push(s.clone());
                continue;
            };
            if let Some((key, val)) = k.split_once('=') {
                a.flags.insert(key.to_string(), val.to_string());
                continue;
            }
            // --temp é booleana e não consome o próximo argumento.
            if k != "temp" && i < input.len() && !input[i].starts_with("--") {
                a.flags.insert(k.to_string(), input[i].clone());
                i += 1;
                continue;
            }
            a.flags.insert(k.to_string(), "true".into());
        }
        a
    }

    fn int_flag(&self, name: &str, default: i32) -> Result<i32> {
        match self.flags.get(name) {
            None => Ok(default),
            Some(v) => v
                .parse::<i32>()
                .map_err(|_| Error::msg(format!("--{name} deve ser um número, recebeu {v:?}"))),
        }
    }
}

// --- comandos -------------------------------------------------------------------

fn battery_text(b: &crate::g733::Battery) -> String {
    let state = if !b.active {
        "fone inativo"
    } else if b.charging {
        "carregando"
    } else {
        "descarregando"
    };
    format!("{}% (estimado)  {} mV  {}", b.percent, b.millivolts, state)
}

fn battery(h: &Headset, _: &Args) -> Result<()> {
    crate::outln!("{}", battery_text(&h.battery()?));
    Ok(())
}

fn preset_name(gains: &[i32]) -> String {
    match match_preset(gains) {
        Some(i) => EQ_PRESETS[i].name.to_string(),
        None => "Personalizado".into(),
    }
}

fn auto_off_text(min: i32) -> String {
    if min == 0 {
        "nunca".into()
    } else {
        format!("{min} min")
    }
}

fn status(h: &Headset, _: &Args) -> Result<()> {
    h.ping()?;
    crate::outln!("{}", h.name().unwrap_or_default());
    let row = |k: &str, v: String| crate::outln!("  {k:<16} {v}");
    if let Ok(b) = h.battery() {
        row("Bateria", battery_text(&b));
    }
    if let Ok(zones) = h.zones() {
        let parts: Vec<String> = zones
            .iter()
            .map(|z| {
                let desc = h.light(z.index).map(|l| l.to_string()).unwrap_or_else(|_| "?".into());
                format!("{}: {}", z.name(), desc)
            })
            .collect();
        row("Luzes", parts.join("  ·  "));
    }
    if let crate::eq_apo::Status::Ready(dir) = crate::eq_apo::detect() {
        let gains = crate::eq_apo::read_gains(&dir);
        row("Equalizador", format!("{}  {:?}", preset_name(&gains), gains));
    }
    if let Ok(v) = h.sidetone() {
        row("Sidetone", format!("{v}%"));
    }
    if let Ok(v) = h.auto_off() {
        row("Auto-desligar", auto_off_text(v));
    }
    Ok(())
}

fn info(h: &Headset, _: &Args) -> Result<()> {
    h.ping()?;
    crate::outln!("{}  (046d:{:04x})", h.name().unwrap_or_default(), h.product_id);
    if let Ok(fw) = h.firmware() {
        for f in fw {
            crate::outln!("  {f}");
        }
    }
    crate::outln!("\nFeatures HID++");
    let (features, err) = h.features();
    for f in &features {
        crate::outln!("  #{:<2} 0x{:04x} v{:<2} {}", f.index, f.id, f.version, f.name);
    }
    if let Some(e) = err {
        return Err(e);
    }
    if let Ok(zones) = h.zones() {
        crate::outln!("\nZonas de LED");
        for z in &zones {
            let effs: Vec<String> = z.effects.iter().map(|e| e.to_string()).collect();
            crate::outln!("  {} {:<7} loc 0x{:04x}  efeitos: {}", z.index, z.name(), z.location, effs.join(", "));
        }
    }
    if let Ok(eqi) = h.eq_info() {
        let bands: Vec<String> = eqi.bands.iter().map(|b| band_label(*b)).collect();
        crate::outln!(
            "\nEqualizador  {} bandas ({} Hz), {:+} a {:+} dB",
            eqi.bands.len(),
            bands.join(" "),
            eqi.min,
            eqi.max
        );
    }
    Ok(())
}

fn lights(h: &Headset, a: &Args) -> Result<()> {
    let zones = h.zones()?;
    let Some(effect_name) = a.pos.first() else {
        for z in &zones {
            match h.light(z.index) {
                Ok(l) => crate::outln!("{:<7} {}", z.name(), l),
                Err(e) => crate::outln!("{:<7} ? ({})", z.name(), e),
            }
        }
        return Ok(());
    };

    let effect = match effect_name.to_lowercase().as_str() {
        "off" | "desligar" | "apagar" => Effect::OFF,
        "static" | "fixa" | "cor" | "on" | "solid" => Effect::STATIC,
        "breathe" | "respirar" => Effect::BREATHE,
        "cycle" | "ciclo" | "rainbow" => Effect::CYCLE,
        _ => {
            return Err(Error::msg(format!(
                "efeito desconhecido {effect_name:?} (off, static, breathe, cycle)"
            )))
        }
    };
    let mut l = Light::new(effect);
    if effect.uses_color() {
        l.color = Rgb { r: 0x00, g: 0xB6, b: 0xFF };
        if let Some(c) = a.pos.get(1) {
            l.color = parse_color(c)?;
        }
    }
    l.brightness = a.int_flag("brightness", 100)?;
    if !(0..=100).contains(&l.brightness) {
        return Err(Error::msg(format!("--brightness deve ficar entre 0 e 100, recebeu {}", l.brightness)));
    }
    l.period_ms = a.int_flag("period", effect.default_period())?;

    let targets = pick_zones(&zones, a.flags.get("zone").map(String::as_str).unwrap_or(""))?;
    let persist = !a.flags.contains_key("temp");
    let mut applied = 0;
    let mut chosen: Vec<(u8, Light)> = Vec::new();
    for z in &targets {
        if !z.supports(effect) {
            crate::outln!("{:<7} não suporta {}, ignorando", z.name(), effect.label());
            continue;
        }
        h.set_light(z.index, &l, persist).map_err(|e| Error::msg(format!("{}: {e}", z.name())))?;
        applied += 1;
        chosen.push((z.index, l));
        crate::outln!("{:<7} {}", z.name(), l);
    }
    if applied == 0 {
        return Err(Error::msg("nenhuma zona foi alterada"));
    }
    // Guarda a escolha: o monitor (`watch`) a reaplica depois de atualizações e religamentos.
    if let Err(e) = crate::lights::save_lights(&chosen) {
        crate::errln!("aviso: não consegui salvar a iluminação escolhida: {e}");
    }
    if persist {
        crate::outln!("(gravado na memória do fone)");
    } else {
        crate::outln!("(temporário: volta ao normal quando o fone desligar)");
    }
    Ok(())
}

/// Resolve --zone em português ou inglês (logo, strips/faixas, all/todas) ou
/// pelo índice.
fn pick_zones(zones: &[Zone], sel: &str) -> Result<Vec<Zone>> {
    let mut sel = sel.trim().to_lowercase();
    match sel.as_str() {
        "" | "all" | "todas" | "ambas" | "both" => return Ok(zones.to_vec()),
        "faixas" | "faixa" | "strip" | "primary" => sel = "strips".into(),
        _ => {}
    }
    zones
        .iter()
        .find(|z| z.id() == sel || z.index.to_string() == sel)
        .map(|z| vec![z.clone()])
        .ok_or_else(|| Error::msg(format!("a zona {sel:?} não existe (logo, faixas, todas)")))
}

fn sidetone(h: &Headset, a: &Args) -> Result<()> {
    let Some(arg) = a.pos.first() else {
        crate::outln!("{}%", h.sidetone()?);
        return Ok(());
    };
    let v = arg
        .trim_end_matches('%')
        .parse::<i32>()
        .ok()
        .filter(|v| (0..=100).contains(v))
        .ok_or_else(|| Error::msg(format!("sidetone deve ficar entre 0 e 100, recebeu {arg:?}")))?;
    h.set_sidetone(v)?;
    crate::outln!("sidetone {v}%");
    Ok(())
}

fn is_eq_diagnose(rest: &[String]) -> bool {
    rest.first().is_some_and(|s| matches!(s.to_lowercase().as_str(), "diagnose" | "diagnostico" | "diagnóstico"))
}

/// Faixa de ganho aceita, em dB.
const EQ_RANGE: i32 = 12;

fn eq(a: &Args) -> Result<()> {
    use crate::eq_apo::{self, Status, BANDS_HZ};
    let bands: Vec<i32> = BANDS_HZ.iter().map(|&hz| hz as i32).collect();
    let status = eq_apo::detect();
    let sub = a.pos.first().map(|s| s.to_lowercase()).unwrap_or_default();
    let gains: Vec<i32> = match sub.as_str() {
        "" => {
            let gains = match &status {
                Status::Ready(dir) => eq_apo::read_gains(dir),
                Status::NotInstalled => [0; 10],
            };
            print_eq(&bands, &gains);
            let apo = if matches!(status, Status::Ready(_)) { "instalado" } else { "não instalado" };
            crate::outln!("Equalizer APO: {apo}");
            return Ok(());
        }
        "presets" => {
            for p in EQ_PRESETS.iter() {
                crate::outln!("  {:<20} {:?}", p.name, p.gains(bands.len()));
            }
            return Ok(());
        }
        "install" | "instalar" | "setup" => {
            match status {
                Status::Ready(_) => {
                    eq_apo::open_device_selector().map_err(|e| Error::msg(e.to_string()))?;
                    crate::outln!("Marque o G733 em Reprodução e reinicie o PC se for pedido.");
                }
                Status::NotInstalled => {
                    eq_apo::open_download_page().map_err(|e| Error::msg(e.to_string()))?;
                    crate::outln!("Baixe e instale o Equalizer APO, marque o G733 em Reprodução e reinicie o PC.");
                }
            }
            return Ok(());
        }
        "flat" | "reset" | "plano" => vec![0; bands.len()],
        "preset" => {
            let name = a.pos[1..].join(" ");
            if name.is_empty() {
                return Err(Error::msg("informe o preset (logihub eq presets)"));
            }
            match find_preset(&name) {
                Some(p) => p.gains(bands.len()),
                None => return Err(Error::msg(format!("o preset {name:?} não existe (logihub eq presets)"))),
            }
        }
        "set" => {
            let raw = a.pos[1..].join(",");
            let mut gains = Vec::new();
            for f in raw.split([',', ' ']).filter(|s| !s.is_empty()) {
                gains.push(f.parse::<i32>().map_err(|_| Error::msg(format!("ganho inválido {f:?}")))?);
            }
            if gains.len() != bands.len() {
                return Err(Error::msg(format!(
                    "são necessários {} ganhos (um por banda), recebeu {}",
                    bands.len(),
                    gains.len()
                )));
            }
            if let Some(g) = gains.iter().find(|g| g.abs() > EQ_RANGE) {
                return Err(Error::msg(format!("ganho {g} fora de -{EQ_RANGE}..+{EQ_RANGE} dB")));
            }
            gains
        }
        other => return Err(Error::msg(format!("subcomando de eq desconhecido {other:?}"))),
    };
    let Status::Ready(dir) = status else {
        eq_apo::open_download_page().map_err(|e| Error::msg(e.to_string()))?;
        return Err(Error::msg(
            "o Equalizer APO não está instalado. Abri a página de download: instale, marque o G733 \
             em Reprodução, reinicie o PC e tente de novo",
        ));
    };
    let values: [f64; 10] = std::array::from_fn(|i| f64::from(gains[i]));
    eq_apo::apply(&dir, &values).map_err(|e| Error::msg(format!("não consegui gravar o EQ em {}: {e}", dir.display())))?;
    print_eq(&bands, &gains);
    Ok(())
}

/// Regrava o EQ atual com cada modo de gravação e mostra o que o headset aceita ou recusa.
/// Como os ganhos regravados são os que já estão no headset, o som não muda.
fn eq_diagnose(h: &Headset, _: &Args) -> Result<()> {
    let info = h.eq_info()?;
    let raw = h.raw(FEAT_EQ, 0, &[])?;
    let text: Vec<String> = raw.iter().map(|b| format!("{b:02x}")).collect();
    crate::outln!("getInfo (bruto): {}", text.join(" "));
    crate::outln!("bandas: {:?} Hz  faixa: {:+}..{:+} dB", info.bands, info.min, info.max);
    let current = h.eq()?;
    crate::outln!("ganhos atuais: {current:?}");
    crate::outln!("regravando os ganhos atuais com cada modo (o som não muda):");
    for (mode, result) in h.eq_write_probe(&current)? {
        match result {
            Ok(()) => crate::outln!("  modo 0x{mode:02x}: aceito"),
            Err(e) => crate::outln!("  modo 0x{mode:02x}: recusado ({})", explain(&e)),
        }
    }
    Ok(())
}

fn print_eq(bands: &[i32], gains: &[i32]) {
    crate::outln!("Preset: {}", preset_name(gains));
    for (i, hz) in bands.iter().enumerate() {
        let g = gains.get(i).copied().unwrap_or(0);
        let pos = "█".repeat(g.max(0) as usize);
        let neg = "█".repeat((-g).max(0) as usize);
        crate::outln!("  {:>6} Hz  {:+3} dB  {:>12}|{:<12}", band_label(*hz), g, neg, pos);
    }
}

fn auto_off(h: &Headset, a: &Args) -> Result<()> {
    let Some(arg) = a.pos.first() else {
        crate::outln!("{}", auto_off_text(h.auto_off()?));
        return Ok(());
    };
    let v = arg
        .parse::<i32>()
        .ok()
        .filter(|v| (0..=255).contains(v))
        .ok_or_else(|| Error::msg(format!("minutos deve ficar entre 0 e 255, recebeu {arg:?}")))?;
    h.set_auto_off(v)?;
    crate::outln!("auto-desligar: {}", auto_off_text(v));
    Ok(())
}

fn raw(h: &Headset, a: &Args) -> Result<()> {
    if a.pos.len() < 2 {
        return Err(Error::msg("uso: logihub raw <feature-hex> <função> [bytes hex...]"));
    }
    let hex = |s: &str| s.trim_start_matches("0x").to_string();
    let fid = u16::from_str_radix(&hex(&a.pos[0]), 16)
        .map_err(|_| Error::msg(format!("feature inválida {:?}", a.pos[0])))?;
    let func = u8::from_str_radix(&hex(&a.pos[1]), 16)
        .ok()
        .filter(|f| *f <= 0x0F)
        .ok_or_else(|| Error::msg(format!("função inválida {:?} (0-f)", a.pos[1])))?;
    let mut params = Vec::new();
    for p in &a.pos[2..] {
        params.push(u8::from_str_radix(&hex(p), 16).map_err(|_| Error::msg(format!("byte inválido {p:?}")))?);
    }
    let r = h.raw(fid, func, &params)?;
    let text: Vec<String> = r.iter().map(|b| format!("{b:02x}")).collect();
    crate::outln!("{}", text.join(" "));
    Ok(())
}

/// Confere SetSWControl e GetSWControl sem encerrar a conexão HID entre as chamadas.
/// Se o controle por software for assumido, libera-o de volta ao firmware ao final.
fn sw_control_test(h: &Headset, _: &Args) -> Result<()> {
    const LED_FEATURE: u16 = 0x8070;

    let before = h.raw(LED_FEATURE, 7, &[])?;
    crate::outln!("GetSWControl antes: {:02x} {:02x}", before[0], before[1]);

    let set_reply = h.raw(LED_FEATURE, 8, &[0x01, 0x01])?;
    crate::outln!("Resposta SetSWControl: {:02x} {:02x}", set_reply[0], set_reply[1]);

    let after = h.raw(LED_FEATURE, 7, &[])?;
    crate::outln!("GetSWControl depois (mesma conexão): {:02x} {:02x}", after[0], after[1]);

    if after[0] != 0 {
        let release_reply = h.raw(LED_FEATURE, 8, &[0x00, 0x00])?;
        crate::outln!("Resposta ao devolver controle ao firmware: {:02x} {:02x}", release_reply[0], release_reply[1]);
        let released = h.raw(LED_FEATURE, 7, &[])?;
        crate::outln!("GetSWControl após liberação: {:02x} {:02x}", released[0], released[1]);
    } else {
        crate::outln!("O controle por software não foi confirmado; nenhuma liberação adicional foi enviada.");
    }
    Ok(())
}


/// Testa o formato de um único byte usado pelo Solaar para 0x8070 LEDControl.
/// Se o headset assumir controle de software, devolve imediatamente ao firmware.
fn sw_control_test_onebyte(h: &Headset, _: &Args) -> Result<()> {
    const LED_FEATURE: u16 = 0x8070;

    let before = h.raw(LED_FEATURE, 7, &[])?;
    crate::outln!("GetSWControl antes: {:02x} {:02x}", before[0], before[1]);

    let set_reply = h.raw(LED_FEATURE, 8, &[0x01])?;
    crate::outln!("Resposta SetSWControl (um byte): {:02x} {:02x}", set_reply[0], set_reply[1]);

    let after = h.raw(LED_FEATURE, 7, &[])?;
    crate::outln!("GetSWControl depois (mesma conexão): {:02x} {:02x}", after[0], after[1]);

    if after[0] != 0 {
        let release_reply = h.raw(LED_FEATURE, 8, &[0x00])?;
        crate::outln!("Resposta ao devolver controle ao firmware: {:02x} {:02x}", release_reply[0], release_reply[1]);
        let released = h.raw(LED_FEATURE, 7, &[])?;
        crate::outln!("GetSWControl após liberação: {:02x} {:02x}", released[0], released[1]);
    } else {
        crate::outln!("Formato de um byte também não ativou o controle; nenhum segundo comando foi enviado.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{keeps_running, run_captured, run_captured_within, ONE_AT_A_TIME};

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn long_running_commands_are_recognised() {
        assert!(keeps_running(&argv(&["watch"])));
        assert!(keeps_running(&argv(&["watch", "--background"])));
        assert!(keeps_running(&argv(&["voice", "run", "--monitor", "G733"])));
        assert!(keeps_running(&argv(&["mouse", "watch"])));
        assert!(keeps_running(&argv(&["background"])));
        assert!(!keeps_running(&argv(&["watch", "stop"])));
        assert!(!keeps_running(&argv(&["voice", "autostart"])));
        assert!(!keeps_running(&argv(&["voice", "show"])));
        assert!(!keeps_running(&argv(&["mouse", "watch", "stop"])));
        assert!(!keeps_running(&argv(&["background", "install"])));
        assert!(!keeps_running(&argv(&["status"])));
        assert!(!keeps_running(&[]));
    }

    #[test]
    fn run_captured_returns_the_text_instead_of_printing_it() {
        let done = run_captured(argv(&["version"]));
        assert_eq!(done.code, 0);
        assert!(done.stdout.starts_with("logihub "), "{:?}", done.stdout);
        assert!(done.stderr.is_empty());
    }

    #[test]
    fn run_captured_gives_up_with_busy_instead_of_queueing_forever() {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let busy = run_captured_within(argv(&["version"]), std::time::Duration::from_millis(80));
        drop(turn);
        assert_eq!(busy.code, 3);
        assert!(busy.stderr.contains("ocupado"));
        assert_eq!(run_captured_within(argv(&["version"]), std::time::Duration::from_secs(5)).code, 0);
    }

    #[test]
    fn run_captured_refuses_commands_that_never_end() {
        let refused = run_captured(argv(&["watch"]));
        assert_eq!(refused.code, 2);
        assert!(refused.stdout.is_empty());
        assert!(refused.stderr.contains("fica em execução"));
    }

    use super::*;
    use crate::lights::test_zone;

    fn args(v: &[&str]) -> Args {
        Args::parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn flags_anywhere_and_forms() {
        let a = args(&["static", "--brightness", "40", "red", "--zone=logo", "--temp"]);
        assert_eq!(a.pos, vec!["static", "red"]);
        assert_eq!(a.flags["brightness"], "40");
        assert_eq!(a.flags["zone"], "logo");
        assert!(a.flags.contains_key("temp"));
    }

    #[test]
    fn temp_does_not_eat_next_positional() {
        let a = args(&["--temp", "static", "red"]);
        assert_eq!(a.pos, vec!["static", "red"]);
        assert!(a.flags.contains_key("temp"));
    }

    #[test]
    fn negative_numbers_stay_positional() {
        let a = args(&["set", "-3,2,1"]);
        assert_eq!(a.pos, vec!["set", "-3,2,1"]);
    }

    #[test]
    fn int_flag_validates() {
        let a = args(&["--period", "abc"]);
        assert!(a.int_flag("period", 1).is_err());
        assert_eq!(a.int_flag("missing", 7).unwrap(), 7);
    }

    #[test]
    fn zone_selection() {
        let zones = vec![test_zone(0, 1), test_zone(1, 2)];
        assert_eq!(pick_zones(&zones, "").unwrap().len(), 2);
        assert_eq!(pick_zones(&zones, "todas").unwrap().len(), 2);
        assert_eq!(pick_zones(&zones, "logo").unwrap()[0].index, 1);
        assert_eq!(pick_zones(&zones, "faixas").unwrap()[0].index, 0);
        assert_eq!(pick_zones(&zones, "1").unwrap()[0].index, 1);
        assert!(pick_zones(&zones, "nada").is_err());
    }
}
